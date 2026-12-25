//! The tabs and frames of the approved design, and everything that a press on them does.
//!
//! ```no_run
//! # fn tabs(state: &mut doma_compositor::state::State) -> Result<(), doma_compositor::tabs::Missing> {
//! let place = doma_look::LookPlace::find();
//! state.set_decor(Box::new(doma_compositor::tabs::Tabs::new(&place)?));
//! # Ok(())
//! # }
//! ```
//!
//! - Colors and sizes come from `crates/look`, letters and boxes from the drawing code of the toolkit. There is no number of
//!   the design in here.
//! - A tab is painted when something on it changes, and a frame once for all windows, see `skin`. Moving a window and
//!   resizing it paint nothing.
//! - Pressing a tab brings its window to the front, and dragging it moves the whole stack. A tab that was behind another one
//!   changes its place among them, or leaves the stack when it is dragged out. `Super` does the same with the tab in front.
//!   Dropped on another tab, windows are stacked. With `Shift`, the tabs slide along the top of their window. A double-click on
//!   a tab hides the window.
//! - A button does its work when it is let go, unless the pointer has left it. It doesn't bring the window to the front.
//! - [`Dress::style`] knows two words: `temporary` hatches the tab, and `preview` puts stripes around the window as well.
//! - The controls are `window.<app>.tab`, `.close`, `.zoom` and `.resize`.

mod pen;
mod row;
mod skin;
mod tab;

use std::{collections::HashMap, sync::Arc};

use doma_look::{Look, LookPlace, Type};
use doma_screens::protocol::Node;
use doma_toolkit::{MissingFont, TextSpec, px};
use smithay::{
    backend::renderer::element::memory::MemoryRenderBuffer,
    utils::{Point, Rectangle},
};

use self::{
    pen::Pen,
    row::{Knob, Place, Wish},
    skin::{Kind, Skin},
    tab::Shape,
};
use crate::{
    decor::{Act, Answer, Decor, Dress, Fill, Paint, Pointer, Spot, habits},
    seat::LEFT,
    wm::{Edges, Frame, Insets, Part, Rect, Size, StackId, WindowId},
};

/// Something that comes with Doma isn't there.
#[derive(Debug, thiserror::Error)]
#[error("Windows can't have tabs. {0}")]
pub struct Missing(#[from] MissingFont);

/// So many scales are remembered for each tab: those of the displays it can be on, and one for a picture of the window.
const SCALES: usize = 4;

/// Doma's tabs and frames.
pub struct Tabs {
    place: LookPlace,
    look: Arc<Look>,
    pen: Pen,
    stacks: HashMap<StackId, Kept>,
    skins: HashMap<(Kind, u32), Skin>,
    grips: HashMap<(bool, u32), MemoryRenderBuffer>,
    /// The button that the pointer is on, and the one that is held down.
    over: Option<(WindowId, Knob)>,
    held: Option<(WindowId, Knob)>,
}

/// What there is for one stack.
struct Kept {
    row: Vec<Place>,
    /// Behind the content, so that nothing shines through what an app leaves empty.
    ground: Fill,
    tabs: HashMap<WindowId, Vec<Painted>>,
}

struct Painted {
    shape: Shape,
    place: Place,
    scale: f32,
    /// Between two pixels, the same tab can be one pixel wider than elsewhere.
    size: doma_toolkit::Size,
    margin: i32,
    picture: MemoryRenderBuffer,
}

fn kind(dress: &Dress) -> Kind {
    match dress.style.as_str() {
        PREVIEW => Kind::Preview,
        _ if dress.stack.active => Kind::Front,
        _ => Kind::Idle,
    }
}

const PREVIEW: &str = "preview";
const TEMPORARY: &str = "temporary";

impl Tabs {
    /// With the look from this place. Fails if a font of it isn't there.
    pub fn new(place: &LookPlace) -> Result<Tabs, Missing> {
        let (look, problem) = place.load();
        if let Some(problem) = problem {
            tracing::warn!("{problem}");
        }
        Ok(Tabs {
            pen: Pen::new(place, &look)?,
            place: place.clone(),
            look,
            stacks: HashMap::new(),
            skins: HashMap::new(),
            grips: HashMap::new(),
            over: None,
            held: None,
        })
    }

    /// How many pictures were painted so far. It stays the same while windows only move.
    pub fn painted(&self) -> u64 {
        self.pen.painted
    }

    /// The frame in logical pixels.
    fn insets(&self, dress: &Dress) -> Insets {
        kind(dress).insets(&self.look, 1.0)
    }

    fn arrange(&mut self, dress: &Dress) -> Vec<Place> {
        let wishes: Vec<Wish> = dress
            .stack
            .tabs
            .iter()
            .map(|tab| {
                let spec = TextSpec::new(tab.title.clone(), Type::Tab);
                let text = self.pen.text(&spec, &self.look, 1.0);
                Wish {
                    window: tab.window,
                    // The design leaves a pixel for letters that lean to the right.
                    title: text.size().width + 1,
                }
            })
            .collect();
        row::places(
            &wishes,
            dress.stack.front,
            dress.stack.resizable,
            dress.stack.size.width,
            dress.stack.slide,
            self.insets(dress),
            &self.look,
        )
    }

    /// The button at a spot.
    fn knob_at(&self, dress: &Dress, spot: Spot) -> Option<(WindowId, Knob)> {
        if spot.part != Part::Tab {
            return None;
        }
        let row = &self.stacks.get(&dress.stack.id)?.row;
        let place = row.iter().find(|place| place.window == spot.window)?;
        let x = spot.at.x - f64::from(place.area.x);
        let y = spot.at.y - f64::from(place.area.y);
        let knob = place.knob_at(x as f32, y as f32, &self.look)?;
        Some((spot.window, knob))
    }

    fn shape(&self, dress: &Dress, place: &Place) -> Shape {
        let tab = dress
            .stack
            .tabs
            .iter()
            .find(|tab| tab.window == place.window);
        let hot = self.over.filter(|(window, _)| *window == place.window);
        Shape {
            title: tab.map(|tab| tab.title.clone()).unwrap_or_default(),
            width: place.area.width,
            cut: place.cut.then_some(place.title.1),
            front: place.front,
            active: dress.stack.active,
            target: dress.drop.is_some(),
            temporary: place.front && matches!(dress.style.as_str(), TEMPORARY | PREVIEW),
            zoom: place.zoom,
            // While another button is held down, this one doesn't light up.
            hot: hot
                .filter(|over| self.held.is_none_or(|held| held == *over))
                .map(|(_, knob)| (knob, self.held.is_some())),
        }
    }

    fn paint_tab(
        &mut self,
        dress: &Dress,
        place: &Place,
        scale: f32,
        border: Insets,
    ) -> Option<Paint> {
        let look = self.look.clone();
        let shape = self.shape(dress, place);
        // The left edge of the frame is so many pixels to the left of the content.
        let from_frame = place.area.x + self.insets(dress).left;
        let edge = |logical: i32| (logical as f32 * scale).round() as i32;
        let left = edge(from_frame);
        let size = doma_toolkit::Size::new(
            edge(from_frame + place.area.width) - left,
            px(place.area.height as f32, scale),
        );
        let kept = self.stacks.get_mut(&dress.stack.id)?;
        let known = kept.tabs.entry(place.window).or_default();
        let at = known.iter().position(|painted| painted.scale == scale);
        let (margin, picture) = match at.map(|at| &known[at]) {
            Some(painted)
                if painted.shape == shape
                    && painted.place.title == place.title
                    && painted.size == size =>
            {
                (painted.margin, painted.picture.clone())
            }
            _ => {
                let margin = shape.margin(&look, scale);
                let ops = shape.draw(place, size, &look, scale, &mut self.pen);
                let whole =
                    doma_toolkit::Size::new(size.width + 2 * margin, size.height + 2 * margin);
                let picture = self.pen.paint(whole, ops);
                if let Some(at) = at {
                    known.remove(at);
                } else if known.len() >= SCALES {
                    known.remove(0);
                }
                known.push(Painted {
                    shape,
                    place: place.clone(),
                    scale,
                    size,
                    margin,
                    picture: picture.clone(),
                });
                (margin, picture)
            }
        };
        // Its last line covers the first one of the frame.
        let line = px(look.size.tab.overlap, scale);
        let corner = Point::default();
        let left = border.left - left;
        let bottom = line - border.top;
        Some(Paint::Edge {
            from: corner,
            to: corner,
            beyond: Insets::new(
                left + margin,
                size.height - bottom + margin,
                size.width - left + margin,
                bottom + margin,
            ),
            picture,
            skip: Point::default(),
        })
    }
}

impl Decor for Tabs {
    fn usual(&self) -> (Frame, Rect) {
        let kind = Kind::Idle;
        let border = kind.insets(&self.look, 1.0);
        let wish = [Wish {
            window: WindowId(0),
            title: self.look.size.tab.title_max.round() as i32,
        }];
        let width = self.look.size.window.min_width.round() as i32;
        let row = row::places(&wish, WindowId(0), true, width, 0, border, &self.look);
        let tab = row.first().map(|place| place.area).unwrap_or_default();
        (self.frame(border, true), tab)
    }

    fn layout(&mut self, dress: &Dress) -> Frame {
        let row = self.arrange(dress);
        let mut frame = self.frame(self.insets(dress), dress.stack.resizable);
        frame.tabs = row.iter().map(|place| (place.window, place.area)).collect();
        // Nobody can make a window smaller than this. One that is smaller by itself stays as it is.
        let window = &self.look.size.window;
        let least = |size: f32, before: i32, after: i32| size.round() as i32 - before - after;
        let border = frame.border;
        frame.smallest = Size::new(
            least(window.min_width, border.left, border.right),
            least(window.min_height, border.top, border.bottom),
        )
        .min(dress.stack.size);
        let kept = self.stacks.entry(dress.stack.id).or_insert_with(|| Kept {
            row: Vec::new(),
            ground: Fill::new(Rectangle::default(), [0.0; 4]),
            tabs: HashMap::new(),
        });
        kept.tabs
            .retain(|window, _| row.iter().any(|place| place.window == *window));
        let before = std::mem::replace(&mut kept.row, row);
        let gone = before
            .iter()
            .map(|place| place.window)
            .filter(|window| frame.tab(*window).is_none())
            .collect();
        self.let_go(gone);
        frame
    }

    fn paint(&mut self, dress: &Dress, scale: f64) -> Vec<Paint> {
        let scale = scale as f32;
        let kind = kind(dress);
        let look = self.look.clone();
        let Some(kept) = self.stacks.get_mut(&dress.stack.id) else {
            return Vec::new();
        };
        let row = kept.row.clone();
        let size = dress.stack.size;
        kept.ground.set(
            Rectangle::from_size((size.width, size.height).into()),
            color(look.color(doma_look::Paint::Face)),
        );
        let ground = kept.ground.clone();

        let skin = self
            .skins
            .entry((kind, scale.to_bits()))
            .or_insert_with(|| Skin::new(kind, &look, scale, &mut self.pen));
        let border = skin.insets();
        let mut frame = Vec::new();
        skin.around(size, &look, &mut self.pen, &mut frame);

        let mut paints: Vec<Paint> = row
            .iter()
            .rev()
            .filter_map(|place| self.paint_tab(dress, place, scale, border))
            .collect();
        paints.push(Paint::Fill(ground));
        paints.append(&mut frame);
        paints
    }

    fn over(&mut self, dress: &Dress, scale: f64) -> Vec<Paint> {
        if !dress.stack.resizable {
            return Vec::new();
        }
        let scale = scale as f32;
        let kind = kind(dress);
        let look = self.look.clone();
        let preview = kind == Kind::Preview;
        let picture = self
            .grips
            .entry((preview, scale.to_bits()))
            .or_insert_with(|| {
                let dots = self.pen.grip(&look, scale);
                pen::buffer(&if preview { tab::brighter(dots) } else { dots })
            })
            .clone();
        // The design counts from the inside of the line around the frame.
        let border = kind.insets(&look, scale);
        let line = px(look.size.window.border, scale);
        let inset = px(look.size.window.grip_inset, scale);
        let mark = px(look.size.window.grip_mark, scale);
        let right = border.right - line - inset;
        let bottom = border.bottom - line - inset;
        let size = dress.stack.size;
        let corner = Point::new(size.width, size.height);
        vec![Paint::Edge {
            from: corner,
            to: corner,
            beyond: Insets::new(mark - right, mark - bottom, right, bottom),
            picture,
            skip: Point::default(),
        }]
    }

    fn pointer(&mut self, dress: &Dress, spot: Spot, event: Pointer) -> Answer {
        let before = (self.over, self.held);
        let at = self.knob_at(dress, spot);
        let mut answer = Answer::default();
        match event {
            Pointer::Leave => {
                (self.over, self.held) = (None, None);
            }
            Pointer::Move => {
                self.over = at;
                if at.is_none() && dress.stack.resizable {
                    answer = habits(spot, event);
                }
            }
            Pointer::Press { button, .. } if at.is_some() => {
                self.over = at;
                if button == LEFT {
                    self.held = at;
                }
            }
            Pointer::Press { button, count } => {
                self.over = None;
                answer = self.press(dress, spot, button, count);
            }
            Pointer::Release { button: LEFT } => {
                if let Some((window, knob)) = self.held.take()
                    && at == Some((window, knob))
                {
                    answer.acts.push(match knob {
                        Knob::Close => Act::Close(window),
                        Knob::Zoom => Act::Zoom(window),
                    });
                }
                self.over = at;
            }
            Pointer::Release { .. } => {}
        }
        answer.repaint |= before != (self.over, self.held);
        answer
    }

    fn controls(&self, dress: &Dress) -> Vec<Node> {
        let Some(kept) = self.stacks.get(&dress.stack.id) else {
            return Vec::new();
        };
        let named = |window: WindowId, what: &str| {
            let at = dress.stack.tabs.iter().position(|tab| tab.window == window);
            let app = at
                .and_then(|at| dress.apps.get(at))
                .filter(|app| !app.is_empty());
            match app {
                Some(app) => format!("window.{app}.{what}"),
                None => format!("window.{what}"),
            }
        };
        let click = || vec!["click".to_owned()];
        let mut controls = Vec::new();
        for place in &kept.row {
            let (x, y) = (f64::from(place.area.x), f64::from(place.area.y));
            let title = dress
                .stack
                .tabs
                .iter()
                .find(|tab| tab.window == place.window);
            controls.push(Node {
                id: named(place.window, "tab"),
                role: "tab".into(),
                name: title.map(|tab| tab.title.to_string()).unwrap_or_default(),
                value: Some(&dress.label)
                    .filter(|label| place.front && !label.is_empty())
                    .cloned(),
                bounds: doma_screens::protocol::Rect {
                    x,
                    y,
                    width: f64::from(place.area.width),
                    height: f64::from(place.area.height),
                },
                selected: place.front,
                actions: click(),
                ..Node::default()
            });
            for (knob, id, name) in [
                (Knob::Close, "close", "Close"),
                (Knob::Zoom, "zoom", "Zoom"),
            ] {
                let Some((left, top, width, height)) = place.knob(knob, &self.look) else {
                    continue;
                };
                controls.push(Node {
                    id: named(place.window, id),
                    role: "button".into(),
                    name: name.into(),
                    bounds: doma_screens::protocol::Rect {
                        x: x + f64::from(left),
                        y: y + f64::from(top),
                        width: f64::from(width),
                        height: f64::from(height),
                    },
                    actions: click(),
                    ..Node::default()
                });
            }
        }
        if dress.stack.resizable {
            let window = &self.look.size.window;
            let border = self.insets(dress);
            let side = f64::from(window.grip);
            // The line around the frame isn't part of it.
            let end =
                |size: i32, border: i32| f64::from(size + border) - f64::from(window.border) - side;
            controls.push(Node {
                id: named(dress.stack.front, "resize"),
                role: "splitter".into(),
                name: "Resize".into(),
                bounds: doma_screens::protocol::Rect {
                    x: end(dress.stack.size.width, border.right),
                    y: end(dress.stack.size.height, border.bottom),
                    width: side,
                    height: side,
                },
                ..Node::default()
            });
        }
        controls
    }

    fn forget(&mut self, stack: StackId) {
        if let Some(kept) = self.stacks.remove(&stack) {
            self.let_go(kept.row.iter().map(|place| place.window).collect());
        }
    }

    fn reload(&mut self) {
        let fresh = self.place.read().map_err(|problem| problem.to_string());
        let fresh = fresh.and_then(|look| match Pen::new(&self.place, &look) {
            Ok(pen) => Ok((look, pen)),
            Err(problem) => Err(problem.to_string()),
        });
        match fresh {
            Ok((look, pen)) => {
                let painted = self.pen.painted;
                (self.look, self.pen) = (Arc::new(look), pen);
                self.pen.painted = painted;
                self.stacks.clear();
                self.skins.clear();
                self.grips.clear();
            }
            Err(problem) => tracing::warn!("Tabs stay as they are. {problem}"),
        }
    }
}

impl Tabs {
    fn frame(&self, border: Insets, resizable: bool) -> Frame {
        let window = &self.look.size.window;
        let whole = |size: f32| size.round() as i32;
        if !resizable {
            return Frame {
                border,
                ..Frame::default()
            };
        }
        // The corner that resizes begins inside the line around the frame, and lies partly over the content.
        let grip = whole(window.border + window.grip);
        Frame {
            border,
            tabs: Vec::new(),
            margin: whole(window.side_outside - window.border),
            corner: grip,
            grip: grip - border.right,
            ..Frame::default()
        }
    }

    /// These tabs are gone, perhaps with the pointer on one of their buttons. Nobody will say that it has left.
    fn let_go(&mut self, windows: Vec<WindowId>) {
        for button in [&mut self.over, &mut self.held] {
            button.take_if(|(window, _)| windows.contains(window));
        }
    }

    /// A press beside the buttons.
    fn press(&self, dress: &Dress, spot: Spot, button: u32, count: u32) -> Answer {
        let window = spot.window;
        let mut answer = habits(spot, Pointer::Press { button, count });
        match spot.part {
            Part::Tab if button == LEFT && count == 2 => answer.acts = vec![Act::Minimize(window)],
            // A tab that was behind another one can be pulled out. The one in front takes all of them along.
            Part::Tab if button == LEFT && window != dress.stack.front && !spot.shift => {
                answer.acts = vec![Act::Activate(window), Act::MoveTab(window)];
            }
            Part::Border(edges) if !dress.stack.resizable && edges != Edges::default() => {
                answer.acts = vec![Act::Activate(window)];
            }
            _ => {}
        }
        answer
    }
}

fn color(color: doma_look::Color) -> [f32; 4] {
    [color.r, color.g, color.b, color.a].map(|part| f32::from(part) / 255.0)
}
