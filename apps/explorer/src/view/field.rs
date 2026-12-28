//! What the pointer and the keyboard do on the desktop: select, open, pull a frame around icons, and drag them into a folder,
//! to a window, or to another place.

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
    /// Icons were let go on the desktop: each of them by its number, in logical pixels from the corner.
    Placed(Vec<(usize, i32, i32)>),
}

/// The form that icons of this view have while they are dragged. Other programs see it, so it doesn't say the path.
pub fn own_form(view: &str, folder: &Path) -> String {
    let mut hasher = DefaultHasher::new();
    (view, folder).hash(&mut hasher);
    format!("application/x-doma-icons.{:x}", hasher.finish())
}

/// The control behind the icons.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub places: Places,
    pub selection: Selection,
    /// Which items are folders, so that something can be dropped into them.
    pub folders: Vec<bool>,
    /// The form that tells what comes from here from all others while it is dragged.
    pub own: String,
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
    /// Where the pointer is.
    now: Point,
    /// The item to select alone when the button is let go, because the press was on one of several.
    later: Option<usize>,
    /// The item to open when the button is let go.
    opens: Option<usize>,
    /// What was selected before the frame.
    before: Selection,
}

/// The item that the pointer rests on, to select it after a moment.
#[derive(Default)]
struct Rests(Option<usize>);

/// Where the icons that are on their way out were taken.
#[derive(Default)]
struct Taken(Point);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Target {
    #[default]
    Nothing,
    Folder(usize),
    /// The desktop itself.
    Desk,
    /// Icons of the desktop, that go to another place of it.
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
    }

    fn press(&self, at: Point, button: MouseButton, count: u32, cx: &mut InputCx) -> bool {
        let mods = cx.mods();
        let item = self.places.at(at);
        cx.state::<Rests>().0 = None;
        if button == MouseButton::Left {
            let before = if mods.is_none() {
                Selection::none()
            } else {
                self.selection.clone()
            };
            *cx.state::<Hold>() = Hold {
                from: Some(at),
                item,
                now: at,
                before,
                ..Hold::default()
            };
        }
        let one_click = cx.one_click() && mods.is_none() && button == MouseButton::Left;
        if one_click && count > 1 {
            // The first of the two has opened it already.
            *cx.state::<Hold>() = Hold::default();
            return true;
        }
        if one_click {
            cx.state::<Hold>().opens = item;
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
            (Some(item), MouseButton::Middle) => cx.tell(What::OpenBeside(item)),
            (Some(item), MouseButton::Right) if !self.selection.contains(item) => {
                self.select(item, Mods::NONE, cx);
            }
            _ => {}
        }
        true
    }

    fn moved(&self, at: Point, cx: &mut InputCx) -> bool {
        let far = cx.px(cx.look().size.window.drag_after);
        let hold = cx.state::<Hold>();
        let Some(from) = hold.from else {
            if cx.one_click() {
                self.rest_at(at, cx);
            }
            return false;
        };
        if hold.pull == Pull::Nothing {
            if (at.x - from.x).abs() + (at.y - from.y).abs() < far {
                return true;
            }
            (hold.later, hold.opens) = (None, None);
            if hold.item.is_some() {
                hold.pull = Pull::Files;
                *cx.state::<Taken>() = Taken(from);
                cx.tell(What::PickUp);
                return true;
            }
            hold.pull = Pull::Frame;
        }
        hold.now = at;
        if hold.pull == Pull::Frame {
            let before = hold.before.clone();
            let within = self.places.within(frame(from, at));
            let next: Selection = before.rows().chain(within).collect();
            if next.rows().ne(self.selection.rows()) {
                cx.tell(What::Select(next));
            }
        }
        true
    }

    /// Where one click opens an icon, pointing at it selects it, after a moment.
    fn rest_at(&self, at: Point, cx: &mut InputCx) {
        let item = self.places.at(at);
        if std::mem::replace(&mut cx.state::<Rests>().0, item) != item && item.is_some() {
            cx.wake_after(RESTING);
        }
    }

    /// Something is dragged over it, in these forms.
    fn drag_over(&self, at: Point, kinds: &[String], cx: &mut InputCx) -> bool {
        let own = kinds.contains(&self.own);
        let files = kinds.iter().any(|kind| kind == FILES);
        let target = match own || files {
            true => self.target(at, own, files),
            false => Target::Nothing,
        };
        *cx.state::<Target>() = target;
        if target == Target::Nothing {
            return false;
        }
        cx.accept(match files {
            true => FILES,
            false => self.own.as_str(),
        });
        true
    }

    fn target(&self, place: Point, own: bool, files: bool) -> Target {
        if files
            && let Some(item) = self.places.at(place)
            && self.folders.get(item) == Some(&true)
            && !(own && self.selection.contains(item))
        {
            return Target::Folder(item);
        }
        if own { Target::Place } else { Target::Desk }
    }

    fn drop_here(&self, at: Point, kind: &str, data: &[u8], copy: bool, cx: &mut InputCx) {
        let target = std::mem::take(cx.state::<Target>());
        let Taken(from) = std::mem::take(cx.state::<Taken>());
        let scale = cx.scale();
        let row = match target {
            Target::Nothing => return,
            Target::Folder(item) => Some(item),
            Target::Desk => None,
            Target::Place => {
                // The others stay where they are, or they would move up into the gap.
                let now = |item: usize| {
                    let place = self.places.of(item)?;
                    let logical = |px: i32| (px.max(0) as f32 / scale).round() as i32;
                    let (x, y) = match self.selection.contains(item) {
                        true => (place.x + at.x - from.x, place.y + at.y - from.y),
                        false => (place.x, place.y),
                    };
                    Some((item, logical(x), logical(y)))
                };
                let all = (0..self.places.count()).filter_map(now).collect();
                say(Said::Placed(all), cx);
                return;
            }
        };
        cx.tell(What::Drop(Dropped {
            kind: kind.to_owned(),
            data: data.to_vec(),
            row,
            group: None,
            at: (at.x as f32 / scale, at.y as f32 / scale),
            copy,
        }));
    }

    fn let_go(&self, inside: bool, cx: &mut InputCx) {
        let hold = std::mem::take(cx.state::<Hold>());
        if hold.pull == Pull::Nothing
            && let Some(item) = hold.later
        {
            self.select(item, Mods::NONE, cx);
        }
        if let Some(item) = hold.opens.filter(|_| inside) {
            cx.tell(What::Open(item));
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
            // At the icon it is about.
            let place = lead.or_else(|| self.selection.rows().next());
            let place = place.filter(|item| self.selection.contains(*item));
            let Some(place) = place.and_then(|item| self.places.of(item)) else {
                return false;
            };
            cx.open_own_menu(MenuPlace::Below(place));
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
        let next = match (press.key, lead) {
            (Key::Home, _) => Some(0),
            (Key::End, _) => Some(count - 1),
            (Key::Up | Key::Down | Key::Left | Key::Right | Key::PageUp | Key::PageDown, None) => {
                Some(0)
            }
            (Key::Up, Some(at)) => Some(self.places.next(at, (0, -1)).unwrap_or(at)),
            (Key::Down, Some(at)) => Some(self.places.next(at, (0, 1)).unwrap_or(at)),
            (Key::Left, Some(at)) => Some(self.places.next(at, (-1, 0)).unwrap_or(at)),
            (Key::Right, Some(at)) => Some(self.places.next(at, (1, 0)).unwrap_or(at)),
            (Key::PageUp, Some(_)) => Some(0),
            (Key::PageDown, Some(_)) => Some(count - 1),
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
}

/// The frame between two places, whichever way it was pulled.
fn frame(from: Point, to: Point) -> Rect {
    Rect::from_edges(
        from.x.min(to.x),
        from.y.min(to.y),
        from.x.max(to.x) + 1,
        from.y.max(to.y) + 1,
    )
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
            Input::Release { inside, .. } => {
                self.let_go(*inside, cx);
                true
            }
            Input::Leave => {
                cx.state::<Rests>().0 = None;
                false
            }
            Input::Wake => {
                // Whoever holds Ctrl or Shift is picking several, and rests on the next one before the click.
                let rests = cx
                    .state::<Rests>()
                    .0
                    .filter(|_| cx.window_is_active() && cx.mods().is_none());
                if let Some(item) = rests.filter(|item| !self.selection.contains(*item)) {
                    self.select(item, Mods::NONE, cx);
                }
                true
            }
            Input::Lost => {
                *cx.state::<Hold>() = Hold::default();
                true
            }
            Input::Key(press) => self.key(press, cx),
            Input::DragOver { at, kinds } => self.drag_over(*at, kinds, cx),
            Input::DragLeave => {
                *cx.state::<Target>() = Target::Nothing;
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
        let target = *cx.state::<Target>();
        let hold = cx.state::<Hold>();
        let marked = match (hold.pull, hold.from, target) {
            (Pull::Frame, Some(from), _) => Some(frame(from, hold.now)),
            (.., Target::Folder(item)) => self.places.of(item),
            _ => None,
        };
        let Some(place) = marked.map(|place| place.translate(origin.x, origin.y)) else {
            return;
        };
        let (light, line) = (cx.look.color(Paint::Light), cx.px(1.0));
        let (right, bottom) = (place.right() - line, place.bottom() - line);
        for side in [
            Rect::new(place.x, place.y, place.width, line),
            Rect::new(place.x, bottom, place.width, line),
            Rect::new(place.x, place.y, line, place.height),
            Rect::new(right, place.y, line, place.height),
        ] {
            cx.dotted(side, light);
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn has_focus_ring(&self) -> bool {
        false
    }

    fn place_of(&self, item: usize, _: &mut MeasureCx) -> Option<(i32, i32)> {
        self.places.of(item).map(|place| (place.y, place.height))
    }
}
