//! What the pointer and the keyboard do in a folder's window: select, open, pull a frame around files, and drag them
//! across the line between kept and temporary, into a folder, or to another place.

use super::places::Places;
use crate::model::Ground;
use doma_toolkit::*;
use serde::{Deserialize, Serialize};

/// What the field tells the app besides [`What::Select`] and [`What::Open`], as [`What::Custom`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Said {
    /// Somebody typed the beginning of a name.
    Typed(String),
    /// The selected files were let go here.
    Dropped {
        /// On this folder.
        onto: Option<usize>,
        /// Over this ground.
        ground: Option<String>,
        /// Or here: each of them by its number, in logical pixels from the corner of its ground.
        places: Vec<(usize, i32, i32)>,
        /// With `Ctrl`: they stay where they are as well.
        copy: bool,
    },
}

pub fn ground_name(ground: Ground) -> &'static str {
    match ground {
        Ground::Kept => "kept",
        Ground::Temporary => "temporary",
        Ground::Plain => "plain",
    }
}

/// What hangs on the pointer while files are dragged.
#[derive(Debug, Clone, PartialEq)]
pub struct Dragged {
    pub icon: String,
    pub temporary: bool,
    pub text: String,
}

/// The control behind the files of one folder.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub places: Places,
    pub selection: Selection,
    /// Which items are folders, so that something can be dropped into them.
    pub folders: Vec<bool>,
    pub dragged: Option<Dragged>,
    /// Whether icons can be put anywhere.
    pub free: bool,
    /// It has the size of its content and never scrolls, as the desktop.
    pub still: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Pull {
    #[default]
    Nothing,
    /// Files hang on the pointer.
    Files,
    /// A frame is pulled around files.
    Frame,
}

/// What it remembers between two movements of the pointer.
#[derive(Default)]
struct Hold {
    /// Where the button went down, in the content.
    from: Option<Point>,
    item: Option<usize>,
    pull: Pull,
    /// Where the pointer is, in the content and in the control.
    now: Point,
    at: Point,
    /// The item to select alone when the button is let go, because the press was on one of several.
    later: Option<usize>,
    /// What was selected before the frame.
    before: Selection,
    /// The folder or the ground under the files.
    target: Target,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Target {
    #[default]
    Nothing,
    Folder(usize),
    Ground(Ground),
}

impl Field {
    fn select(&self, item: usize, mods: Mods, cx: &mut InputCx) {
        let next = if mods.shift {
            self.selection.extended(item)
        } else if mods.ctrl {
            self.selection.toggled(item)
        } else {
            Selection::one(item)
        };
        if next != self.selection {
            cx.tell(What::Select(next));
        }
        self.reveal(item, cx);
    }

    fn reveal(&self, item: usize, cx: &mut InputCx) {
        if let Some(place) = self.places.of(item) {
            cx.reveal(Rect::new(0, place.y, 1, place.height));
        }
    }

    /// The place in the content, or `None` beside it.
    fn inside(&self, at: Point, cx: &InputCx) -> Option<Point> {
        if self.still {
            return Rect::from_size(cx.rect().size()).contains(at).then_some(at);
        }
        cx.in_content(at)
    }

    /// The place in the content. Unlike [`Field::inside`] also beside it, while a button is held.
    fn content_at(&self, at: Point, cx: &InputCx) -> Option<Point> {
        if self.still {
            return Some(at);
        }
        let inside = Point::new(at.x.clamp(0, cx.port().width.max(1) - 1), at.y);
        cx.in_content(inside).or_else(|| {
            // Above or below what shows: the nearest line that does, and as much further.
            let top = cx.rect().height - cx.port().height;
            let line = at.y.clamp(top, cx.rect().height - 1);
            let near = cx.in_content(Point::new(inside.x, line))?;
            Some(near.offset(0, at.y - line))
        })
    }

    fn press(&self, at: Point, button: MouseButton, count: u32, cx: &mut InputCx) -> bool {
        let mods = cx.mods();
        let Some(place) = self.inside(at, cx) else {
            return false;
        };
        let item = self.places.at(place);
        if button == MouseButton::Left {
            let before = if mods.is_none() {
                Selection::none()
            } else {
                self.selection.clone()
            };
            *cx.state::<Hold>() = Hold {
                from: Some(place),
                item,
                now: place,
                at,
                before,
                ..Hold::default()
            };
        }
        match (item, button) {
            (None, _) => {
                // Beside the files: nothing is selected any more.
                if !self.selection.is_empty() && mods.is_none() {
                    cx.tell(What::Select(Selection::none()));
                }
            }
            (Some(item), MouseButton::Left) if count == 2 && mods.is_none() => {
                *cx.state::<Hold>() = Hold::default();
                cx.tell(What::Open(item));
            }
            (Some(item), MouseButton::Left) if mods.is_none() && self.selection.contains(item) => {
                if self.selection.len() > 1 {
                    cx.state::<Hold>().later = Some(item);
                }
            }
            (Some(item), MouseButton::Left) => self.select(item, mods, cx),
            (Some(item), MouseButton::Right) if !self.selection.contains(item) => {
                self.select(item, Mods::NONE, cx);
            }
            _ => {}
        }
        true
    }

    fn moved(&self, at: Point, cx: &mut InputCx) -> bool {
        let far = cx.px(cx.look().size.window.drag_after);
        let Some(now) = self.content_at(at, cx) else {
            return false;
        };
        let hold = cx.state::<Hold>();
        let Some(from) = hold.from else { return false };
        if hold.pull == Pull::Nothing {
            if (now.x - from.x).abs() + (now.y - from.y).abs() < far {
                return true;
            }
            hold.pull = if hold.item.is_some() {
                Pull::Files
            } else {
                Pull::Frame
            };
            hold.later = None;
        }
        (hold.now, hold.at) = (now, at);
        match hold.pull {
            Pull::Files => {
                let inside = self.inside(at, cx).is_some();
                let target = if inside {
                    self.target(now, cx)
                } else {
                    Target::Nothing
                };
                cx.state::<Hold>().target = target;
            }
            Pull::Frame => {
                let frame = Rect::from_edges(
                    from.x.min(now.x),
                    from.y.min(now.y),
                    from.x.max(now.x) + 1,
                    from.y.max(now.y) + 1,
                );
                let before = hold.before.clone();
                let within = self.places.within(frame);
                let next: Selection = before.rows().chain(within).collect();
                if next.rows().ne(self.selection.rows()) {
                    cx.tell(What::Select(next));
                }
            }
            Pull::Nothing => {}
        }
        if self.still {
            return true;
        }
        // Goes on at the edge.
        let (top, bottom) = (cx.rect().height - cx.port().height, cx.rect().height);
        if at.y < top {
            cx.scroll_by(0, at.y - top);
        } else if at.y > bottom {
            cx.scroll_by(0, at.y - bottom);
        }
        true
    }

    fn target(&self, now: Point, cx: &mut InputCx) -> Target {
        let own = cx.state::<Hold>().item;
        if let Some(item) = self.places.at(now)
            && self.folders.get(item) == Some(&true)
            && !self.selection.contains(item)
            && Some(item) != own
        {
            return Target::Folder(item);
        }
        // Only another ground is a place to go to.
        let home = own
            .and_then(|own| self.places.of(own))
            .and_then(|place| self.places.ground(place.y));
        match (self.places.ground(now.y), home) {
            (Some(there), Some(here)) if there.ground != here.ground => {
                Target::Ground(there.ground)
            }
            _ => Target::Nothing,
        }
    }

    fn let_go(&self, cx: &mut InputCx) {
        let copy = cx.mods().ctrl;
        let scale = cx.scale();
        let hold = std::mem::take(cx.state::<Hold>());
        match (hold.pull, hold.from) {
            (Pull::Files, Some(from)) => {
                let (onto, ground) = match hold.target {
                    Target::Folder(item) => (Some(item), None),
                    Target::Ground(ground) => (None, Some(ground_name(ground).to_owned())),
                    Target::Nothing if self.free => (None, None),
                    Target::Nothing => return,
                };
                let by = (hold.now.x - from.x, hold.now.y - from.y);
                let place = |item: usize| {
                    let place = self.places.of(item)?;
                    let zone = self.places.ground(place.y)?;
                    let logical = |px: i32| (px.max(0) as f32 / scale).round() as i32;
                    Some((
                        item,
                        logical(place.x + by.0),
                        logical(place.y + by.1 - zone.inside),
                    ))
                };
                let places = match self.free {
                    true => self.selection.rows().filter_map(place).collect(),
                    false => Vec::new(),
                };
                say(
                    Said::Dropped {
                        onto,
                        ground,
                        places,
                        copy,
                    },
                    cx,
                );
            }
            (Pull::Nothing, _) => {
                if let Some(item) = hold.later {
                    self.select(item, Mods::NONE, cx);
                }
            }
            _ => {}
        }
    }

    fn key(&self, press: &KeyPress, cx: &mut InputCx) -> bool {
        let count = self.places.count();
        let lead = self.selection.lead.filter(|lead| *lead < count);
        if press.is(Key::Escape) && cx.state::<Hold>().pull != Pull::Nothing {
            // Everything goes back to where it was.
            let before = std::mem::take(cx.state::<Hold>()).before;
            if before != self.selection && !before.is_empty() {
                cx.tell(What::Select(before));
            }
            return true;
        }
        if press.key == Key::Char('a') && press.mods == Mods::CTRL {
            cx.tell(What::Select(Selection::all(count)));
            return true;
        }
        if press.is(Key::Return) {
            return match lead.filter(|_| !press.repeat && !self.selection.is_empty()) {
                Some(item) => {
                    cx.tell(What::Open(item));
                    true
                }
                None => false,
            };
        }
        if press.mods.alt || press.mods.logo || count == 0 {
            return false;
        }
        if press.key == Key::Char(' ') && press.mods.ctrl {
            if let Some(lead) = lead {
                self.select(lead, Mods::CTRL, cx);
            }
            return true;
        }
        if let Some(text) = press.text.as_deref()
            && !press.mods.ctrl
            && text.chars().all(|letter| !letter.is_control())
            && !text.is_empty()
        {
            say(Said::Typed(text.to_owned()), cx);
            return true;
        }
        let page = self.page(cx);
        let next = match (press.key, lead) {
            (Key::Home, _) => Some(0),
            (Key::End, _) => Some(count - 1),
            (Key::Up | Key::Down | Key::Left | Key::Right | Key::PageUp | Key::PageDown, None) => {
                Some(0)
            }
            (Key::Up, Some(at)) => Some(self.places.next(at, (0, -1)).unwrap_or(at)),
            (Key::Down, Some(at)) => Some(self.places.next(at, (0, 1)).unwrap_or(at)),
            (Key::Left, Some(at)) if self.free => Some(self.places.next(at, (-1, 0)).unwrap_or(at)),
            (Key::Right, Some(at)) if self.free => Some(self.places.next(at, (1, 0)).unwrap_or(at)),
            (Key::PageUp, Some(at)) => Some(self.far(at, -page)),
            (Key::PageDown, Some(at)) => Some(self.far(at, page)),
            _ => None,
        };
        match next {
            Some(next) => {
                self.select(next, press.mods, cx);
                true
            }
            None => false,
        }
    }

    fn page(&self, cx: &InputCx) -> i32 {
        let one = self.places.of(0).map_or(1, |place| place.height).max(1);
        (cx.port().height - one).max(one)
    }

    /// The item about this far above or below.
    fn far(&self, from: usize, by: i32) -> usize {
        let Some(place) = self.places.of(from) else {
            return from;
        };
        let end = if by < 0 {
            0
        } else {
            self.places.count().saturating_sub(1)
        };
        let mut at = from;
        while let Some(next) = self.places.next(at, (0, by.signum())) {
            let there = self.places.of(next).map_or(place.y, |next| next.y);
            if (there - place.y).abs() > by.abs() {
                return at;
            }
            at = next;
        }
        if self.free { at } else { end }
    }
}

fn say(said: Said, cx: &mut InputCx) {
    if let Ok(said) = serde_json::to_value(said) {
        cx.tell(What::Custom(said));
    }
}

impl Control for Field {
    fn lay(&self, _: &View, _: &Look) -> Lay {
        Lay {
            flow: Some(Flow::Column),
            justify: Some(Justify::Start),
            min_width: Some(Len::Px(0.0)),
            min_height: Some(Len::Px(0.0)),
            ..Lay::default()
        }
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        match input {
            Input::Press { button, at, count } => self.press(*at, *button, *count, cx),
            Input::Move { at } => self.moved(*at, cx),
            Input::Release { .. } => {
                self.let_go(cx);
                true
            }
            Input::Lost => {
                *cx.state::<Hold>() = Hold::default();
                true
            }
            Input::Key(press) => self.key(press, cx),
            _ => false,
        }
    }

    fn draw_over(&self, cx: &mut DrawCx) {
        let origin = cx.rect().origin();
        let hold = cx.state::<Hold>();
        let (pull, target) = (hold.pull, hold.target);
        if pull == Pull::Nothing {
            return;
        }
        let at = hold.at.offset(origin.x, origin.y);
        // From a place in the content to one in the window.
        let shift = Point::new(at.x - hold.now.x, at.y - hold.now.y);
        let from = hold.from.unwrap_or_default().offset(shift.x, shift.y);
        let line = cx.px(1.0);
        let blue = cx.look.color(Paint::Select);
        if pull == Pull::Frame {
            let frame = Rect::from_edges(
                from.x.min(at.x),
                from.y.min(at.y),
                from.x.max(at.x),
                from.y.max(at.y),
            );
            cx.fill(frame, Color { a: 40, ..blue });
            outline(frame, line, blue, cx);
            return;
        }
        match target {
            Target::Folder(item) => {
                if let Some(place) = self.places.of(item) {
                    let place = place.translate(shift.x, shift.y);
                    outline(place.intersect(cx.rect()), line * 2, blue, cx);
                }
            }
            Target::Ground(ground) => {
                if let Some(zone) = self
                    .places
                    .zones()
                    .iter()
                    .find(|zone| zone.ground == ground)
                {
                    let last = self.places.zones().last().is_some_and(|last| last == zone);
                    let whole = cx.rect();
                    let bottom = if last {
                        whole.bottom()
                    } else {
                        zone.bottom + shift.y
                    };
                    let place =
                        Rect::from_edges(whole.x, zone.top + shift.y, whole.right(), bottom);
                    outline(place.intersect(whole), line * 2, blue, cx);
                }
            }
            Target::Nothing => {}
        }
        if let Some(dragged) = &self.dragged {
            let icon = cx.px(cx.look.size.icon_small);
            let place = Rect::new(at.x + cx.px(8.0), at.y + cx.px(4.0), icon, icon);
            let state = IconState {
                temporary: dragged.temporary,
                ..IconState::default()
            };
            cx.icon(&dragged.icon, cx.look.size.icon_small, state, place);
            let text = cx.lay_out_as(&TextSpec::new(dragged.text.as_str(), Type::Strong));
            let ink = cx.look.color(Paint::Ink);
            cx.text_in(&text, Point::new(place.right() + cx.px(6.0), place.y), ink);
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn has_focus_ring(&self) -> bool {
        false
    }

    fn actions(&self) -> &'static [&'static str] {
        &["scroll-into-view"]
    }

    fn place_of(&self, item: usize, _: &mut MeasureCx) -> Option<(i32, i32)> {
        self.places.of(item).map(|place| (place.y, place.height))
    }
}

fn outline(rect: Rect, width: i32, color: Color, cx: &mut DrawCx) {
    if !rect.is_empty() {
        cx.push(Op::Outline {
            rect,
            width,
            radius: 0.0,
            color,
        });
    }
}

/// How far something has got, in the bar of the design.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bar(pub u8);

pub fn bar(id: impl Into<String>, percent: u8) -> View {
    View::of(id, Kit::ProgressIndicator, Bar(percent.min(100))).value(percent.min(100).to_string())
}

impl Control for Bar {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        Lay {
            height: Some(Len::Px(look.size.progress.height)),
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn surface(&self, _: &View) -> Option<Part> {
        Some(Part::Progress)
    }

    fn draw(&self, cx: &mut DrawCx) {
        let line = cx.px(1.0);
        let inside = cx.rect().inset(line);
        let done = i64::from(inside.width) * i64::from(self.0) / 100;
        cx.surface_as(
            Part::ProgressBar,
            State::Rest,
            Rect::new(inside.x, inside.y, done as i32, inside.height),
        );
    }
}
