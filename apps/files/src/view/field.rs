//! What the pointer and the keyboard do in a folder's window: select, open, pull a frame around files, and drag them
//! across the line between kept and temporary, into a folder, to another window, or to another place.

use super::places::Places;
use doma_toolkit::*;
use serde::{Deserialize, Serialize};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;

/// What the field tells the app besides [`What::Select`] and [`What::Open`], as [`What::Custom`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Said {
    /// Somebody typed the beginning of a name.
    Typed(String),
    /// Icons were let go on their own ground: each of them by its number, in logical pixels from the corner of its ground.
    Placed(Vec<(usize, i32, i32)>),
}

/// The form that icons of this view have while they are dragged. Other programs see it, so it doesn't say the path.
pub fn own_form(view: &str, folder: &Path) -> String {
    let mut hasher = DefaultHasher::new();
    (view, folder).hash(&mut hasher);
    format!("application/x-doma-icons.{:x}", hasher.finish())
}

/// The control behind the files of one folder.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub places: Places,
    pub selection: Selection,
    /// Which items are folders, so that something can be dropped into them.
    pub folders: Vec<bool>,
    /// The form that tells files of this window from all others while they are dragged.
    pub own: String,
    /// Whether icons can be put anywhere.
    pub free: bool,
    /// It has the size of its content and never scrolls, as the desktop.
    pub still: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Pull {
    #[default]
    Nothing,
    /// Files are on their way out. The rest isn't for this control.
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
}

/// Where the files that are on their way out were taken.
#[derive(Default)]
struct Taken {
    from: Point,
    item: usize,
}

/// What is dragged over it, from here or from elsewhere.
#[derive(Default)]
struct Over {
    target: Target,
    /// Where the pointer is in the control, and in the content.
    at: Point,
    place: Point,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Target {
    #[default]
    Nothing,
    Folder(usize),
    /// This part of the window, by its number.
    Ground(usize),
    /// Icons of this window, that go to another place of it.
    Place,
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
            hold.later = None;
            if let Some(item) = hold.item {
                hold.pull = Pull::Files;
                *cx.state::<Taken>() = Taken { from, item };
                cx.tell(What::PickUp);
                return true;
            }
            hold.pull = Pull::Frame;
        }
        (hold.now, hold.at) = (now, at);
        match hold.pull {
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
            Pull::Files | Pull::Nothing => return true,
        }
        if self.still {
            return true;
        }
        self.scroll_at_edge(at, 0, cx);
        true
    }

    /// Goes on while the pointer is above or below what shows, or nearer to its edge than `near`.
    fn scroll_at_edge(&self, at: Point, near: i32, cx: &mut InputCx) {
        let (top, bottom) = (cx.rect().height - cx.port().height, cx.rect().height);
        if at.y < top + near {
            cx.scroll_by(0, at.y - top - near);
        } else if at.y > bottom - near {
            cx.scroll_by(0, at.y - bottom + near);
        }
    }

    /// Something is dragged over it, in these forms.
    fn drag_over(&self, at: Point, kinds: &[String], cx: &mut InputCx) -> bool {
        let own = kinds.contains(&self.own);
        let files = kinds.iter().any(|kind| kind == FILES);
        let place = self.inside(at, cx).filter(|_| own || files);
        let target = place.map_or(Target::Nothing, |place| {
            self.target(place, own, files, cx.state::<Taken>().item)
        });
        *cx.state::<Over>() = Over {
            target,
            at,
            place: place.unwrap_or_default(),
        };
        if !self.still {
            let near = cx.px(cx.look().size.row / 2.0);
            self.scroll_at_edge(at, near, cx);
        }
        if target == Target::Nothing {
            return false;
        }
        cx.accept(match files {
            true => FILES,
            false => self.own.as_str(),
        });
        true
    }

    fn target(&self, place: Point, own: bool, files: bool, taken: usize) -> Target {
        if files
            && let Some(item) = self.places.at(place)
            && self.folders.get(item) == Some(&true)
            && !(own && self.selection.contains(item))
        {
            return Target::Folder(item);
        }
        let Some(there) = self.places.ground(place.y) else {
            return Target::Nothing;
        };
        let number = self.places.zones().iter().position(|zone| zone == there);
        let here = self
            .places
            .of(taken)
            .and_then(|place| self.places.ground(place.y));
        match number {
            // From elsewhere, all of the window is one place.
            Some(number) if !own || here.is_some_and(|here| here.ground != there.ground) => {
                Target::Ground(number)
            }
            _ if own && self.free => Target::Place,
            _ => Target::Nothing,
        }
    }

    fn drop_here(&self, at: Point, kind: &str, data: &[u8], copy: bool, cx: &mut InputCx) {
        let over = std::mem::take(cx.state::<Over>());
        let taken = std::mem::take(cx.state::<Taken>());
        let place = self.inside(at, cx).unwrap_or(over.place);
        let scale = cx.scale();
        let (row, group) = match over.target {
            Target::Nothing => return,
            Target::Folder(item) => (Some(item), None),
            Target::Ground(number) => (None, Some(number)),
            Target::Place => {
                let by = (place.x - taken.from.x, place.y - taken.from.y);
                let now = |item: usize| {
                    let place = self.places.of(item)?;
                    let zone = self.places.ground(place.y)?;
                    let logical = |px: i32| (px.max(0) as f32 / scale).round() as i32;
                    let y = logical(place.y + by.1 - zone.inside);
                    Some((item, logical(place.x + by.0), y))
                };
                say(
                    Said::Placed(self.selection.rows().filter_map(now).collect()),
                    cx,
                );
                return;
            }
        };
        cx.tell(What::Drop(Dropped {
            kind: kind.to_owned(),
            data: data.to_vec(),
            row,
            group,
            at: (place.x as f32 / scale, place.y as f32 / scale),
            copy,
        }));
    }

    fn let_go(&self, cx: &mut InputCx) {
        let hold = std::mem::take(cx.state::<Hold>());
        if hold.pull == Pull::Nothing
            && let Some(item) = hold.later
        {
            self.select(item, Mods::NONE, cx);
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
        if press.is(Key::Menu) || press.key == Key::F(10) && press.mods == Mods::SHIFT {
            // At the file it is about, or at the edge if that is scrolled away.
            let place = lead.or_else(|| self.selection.rows().next());
            let place = place.filter(|item| self.selection.contains(*item));
            let Some(place) = place.and_then(|item| self.places.of(item)) else {
                return false;
            };
            let (from, shows) = (cx.content_origin(), cx.shows());
            let place = place.translate(from.x, from.y);
            let top = place.y.clamp(shows.y, shows.bottom());
            let bottom = place.bottom().clamp(top, shows.bottom());
            // Below the icon in a list, and below the whole of an icon that has its name under it.
            let left = place.x
                + if self.free {
                    0
                } else {
                    cx.px(cx.look().size.list.item_padding)
                };
            cx.open_own_menu(MenuPlace::Below(Rect::from_edges(
                left,
                top,
                place.right(),
                bottom,
            )));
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
            Input::DragOver { at, kinds } => self.drag_over(*at, kinds, cx),
            Input::DragLeave => {
                *cx.state::<Over>() = Over::default();
                true
            }
            Input::Drop {
                at,
                kind,
                data,
                copy,
            } => {
                self.drop_here(*at, kind, data, *copy, cx);
                true
            }
            _ => false,
        }
    }

    fn draw_over(&self, cx: &mut DrawCx) {
        let origin = cx.rect().origin();
        let line = cx.px(1.0);
        let blue = cx.look.color(Paint::Select);
        let hold = cx.state::<Hold>();
        if hold.pull == Pull::Frame {
            let at = hold.at.offset(origin.x, origin.y);
            // From a place in the content to one in the window.
            let shift = Point::new(at.x - hold.now.x, at.y - hold.now.y);
            let from = hold.from.unwrap_or_default().offset(shift.x, shift.y);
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
        let over = cx.state::<Over>();
        let (target, at, place) = (over.target, over.at, over.place);
        let at = at.offset(origin.x, origin.y);
        let shift = Point::new(at.x - place.x, at.y - place.y);
        let whole = cx.rect();
        let marked = match target {
            Target::Folder(item) => self
                .places
                .of(item)
                .map(|place| place.translate(shift.x, shift.y)),
            Target::Ground(number) => self.places.zones().get(number).map(|zone| {
                let last = number + 1 == self.places.zones().len();
                let bottom = match last {
                    true => whole.bottom(),
                    false => zone.bottom + shift.y,
                };
                Rect::from_edges(whole.x, zone.top + shift.y, whole.right(), bottom)
            }),
            Target::Place | Target::Nothing => None,
        };
        if let Some(marked) = marked {
            outline(marked.intersect(whole), line * 2, blue, cx);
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
