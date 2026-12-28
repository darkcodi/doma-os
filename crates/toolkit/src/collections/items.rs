//! What the pointer and the keyboard do in a list, an icon view or a tree: select, open, pull a frame around items,
//! type the beginning of a name, and carry items somewhere else.

use std::time::Duration;

use doma_look::Dots;

use super::places::{Places, Shape};
use crate::{
    app::ViewCx,
    control::{Control, Input, InputCx, MeasureCx, step},
    draw::DrawCx,
    event::{Key, KeyPress, Mods, MouseButton, Selection, What},
    geometry::{Point, Rect, Size},
    look::{Look, Paint, Part},
    memory::Memory,
    style::{Flow, Justify, Lay, Len},
    view::View,
};

/// Letters that follow each other this fast are one name.
const TYPING: Duration = Duration::from_millis(900);
/// How long the pointer rests on an item until that is selected, where one click opens it.
pub const RESTING: Duration = Duration::from_millis(300);
/// While something is pulled beyond the edge, the list scrolls on this often.
const SCROLLING: Duration = Duration::from_millis(40);

/// The control behind [`List`](crate::List) and [`Icons`](crate::Icons).
#[derive(Debug, Clone, PartialEq)]
pub struct Items {
    pub(super) places: Places,
    pub(super) selection: Selection,
    pub(super) many: bool,
    /// Tells the app what was typed.
    pub(super) typing: bool,
    /// A right-click anywhere in a row is one on its item.
    pub(super) wide_menu: bool,
    /// Items can be dragged out.
    pub(super) carries: bool,
    /// Tells the app when the pointer comes and goes, and when the keyboard goes.
    pub(super) tells_use: bool,
    /// One click opens an item, if the owner wants that for files.
    pub(super) files: bool,
    pub(super) drops: Drops,
    /// Items can be put anywhere in their group. Its corner is this far above its first item.
    pub(super) free: Option<i32>,
    /// For a tree: about the item the keyboard is at.
    pub(super) branch: Option<Lead>,
}

/// Whether the pointer is over the list, as far as the app was told.
#[derive(Default)]
struct Visited(bool);

/// What a list knows of the row the keyboard is at, for the arrow keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Lead {
    pub open: Option<bool>,
    pub parent: Option<usize>,
}

/// What can be dropped here, and where.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct Drops {
    /// The forms it takes, the best first. Nothing can be dropped if there is none.
    pub kinds: Vec<String>,
    /// The items it can be dropped into, of those that show.
    pub into: Vec<usize>,
    /// The groups it can be dropped into.
    pub groups: Vec<bool>,
}

/// Something was dropped on a list, an icon view, or a view that [accepts](View::accepts) it.
#[derive(Debug, Clone, PartialEq)]
pub struct Dropped {
    /// The form it came in, one of those you named.
    pub kind: String,
    pub data: Vec<u8>,
    /// Into this row, such as a folder.
    pub row: Option<usize>,
    /// Over this group.
    pub group: Option<usize>,
    /// Where in the content, in logical pixels.
    pub at: (f32, f32),
    /// With `Ctrl`: it also stays where it was.
    pub copy: bool,
}

impl Dropped {
    /// The data as text.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.data).into_owned()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Pull {
    #[default]
    Nothing,
    /// A frame is pulled around items.
    Frame,
    /// Items are on their way out. The rest is not for this control.
    Out,
}

/// Between two movements of the pointer.
#[derive(Default)]
struct Hold {
    /// Where the button went down, in the content.
    from: Option<Point>,
    on_item: bool,
    pull: Pull,
    /// Where the pointer is, from the corner of the control and in the content.
    at: Point,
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

/// What was typed lately.
#[derive(Default)]
struct Typing(String);

/// Where the items that are on their way out were taken.
#[derive(Default)]
struct Taken {
    from: Point,
    group: Option<usize>,
}

/// Where something would be dropped.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
struct Target {
    item: Option<usize>,
    group: Option<usize>,
    here: bool,
    /// Items of this view go to another place of their group.
    place: bool,
}

/// What is dragged over it.
#[derive(Default, Clone, Copy)]
struct Over {
    /// It came out of here.
    own: bool,
    /// It has a form that can be dropped here.
    fits: bool,
}

impl Items {
    /// The item that would take what is dragged. It looks selected.
    pub(crate) fn dropping(memory: &mut Memory, key: u64) -> Option<usize> {
        memory.state::<Target>(key).item
    }

    fn is_grid(&self) -> bool {
        !matches!(self.places.shape, Shape::Rows { .. })
    }

    fn select(&self, item: usize, mods: Mods, cx: &mut InputCx) {
        let next = if self.many && mods.shift {
            self.selection.extended(item)
        } else if self.many && mods.ctrl {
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
        if let Some((top, height)) = self.shown_with(item) {
            let (left, width) = self.place_across(item).unwrap_or((0, 1));
            cx.reveal(Rect::new(left, top, width, height));
        }
    }

    /// The item at a place of the content. If it shows its name, only that and the icon count.
    fn at(&self, place: Point, cx: &InputCx) -> Option<usize> {
        let item = self.places.at(place)?;
        let known = cx.items.iter().find(|(own, _)| *own == item);
        known
            .is_none_or(|(_, hit)| hit.contains(place))
            .then_some(item)
    }

    /// The items that a frame touches. In a list with names it has to touch the names.
    fn touched(&self, frame: Rect, cx: &InputCx) -> Vec<usize> {
        // Those that don't show are taken to be as wide as those that do.
        let widest = cx.items.iter().map(|(_, hit)| hit.right()).max();
        let far = self.is_grid() || widest.is_none_or(|right| frame.x < right);
        self.places
            .within(frame)
            .filter(|item| {
                let known = cx.items.binary_search_by_key(item, |(own, _)| *own);
                known.map_or(far, |at| cx.items[at].1.intersects(frame))
            })
            .collect()
    }

    /// What should be seen of an item: the first one of a group with the heading above it.
    fn shown_with(&self, item: usize) -> Option<(i32, i32)> {
        let place = self.places.of(item)?;
        let span = self.places.spans[self.places.span_of(item)?];
        let top = if place.y == span.inside {
            span.top
        } else {
            place.y
        };
        Some((top, place.bottom() - top))
    }

    /// The place in the content, or `None` beside it.
    fn inside(at: Point, cx: &InputCx) -> Option<Point> {
        if cx.scrolls() {
            return cx.in_content(at);
        }
        Rect::from_size(cx.rect().size()).contains(at).then_some(at)
    }

    /// The place in the content, also above and below what shows.
    fn around(&self, at: Point, cx: &InputCx) -> Point {
        let Point { x, y } = cx.content_origin();
        at.offset(-x, -y)
    }

    fn press(&self, at: Point, button: MouseButton, count: u32, cx: &mut InputCx) -> bool {
        let mods = cx.mods();
        *cx.state::<Hold>() = Hold::default();
        cx.state::<Rests>().0 = None;
        // Whatever is typed after a click is another name.
        cx.state::<Typing>().0.clear();
        let place = Items::inside(at, cx);
        let item = place.and_then(|place| match button {
            MouseButton::Right if self.wide_menu => self.places.at(place),
            _ => self.at(place, cx),
        });
        if button == MouseButton::Left
            && let Some(place) = place
        {
            let before = if mods.is_none() {
                Selection::none()
            } else {
                self.selection.clone()
            };
            *cx.state::<Hold>() = Hold {
                from: Some(place),
                on_item: item.is_some(),
                at,
                now: place,
                before,
                ..Hold::default()
            };
        }
        let Some(item) = item else {
            // Beside the items: nothing is selected any more.
            if self.many && !self.selection.is_empty() && mods.is_none() {
                cx.tell(What::Select(Selection::none()));
            }
            return true;
        };
        let plain = mods.is_none();
        let one_click = self.files && cx.one_click() && plain && button == MouseButton::Left;
        if one_click && count > 1 {
            // Somebody is used to two of them. The first one has opened it, and here may be something else by now.
            *cx.state::<Hold>() = Hold::default();
            return true;
        }
        if one_click {
            cx.state::<Hold>().opens = Some(item);
        }
        match button {
            MouseButton::Left if count == 2 && plain => {
                *cx.state::<Hold>() = Hold::default();
                cx.tell(What::Open(item));
            }
            MouseButton::Left if plain && self.selection.contains(item) => {
                // It may be the beginning of a drag, so the others stay selected for now.
                if self.selection.len() > 1 {
                    cx.state::<Hold>().later = Some(item);
                }
            }
            MouseButton::Left => self.select(item, mods, cx),
            MouseButton::Middle => cx.tell(What::OpenBeside(item)),
            MouseButton::Right if !self.selection.contains(item) => {
                self.select(item, Mods::NONE, cx);
            }
            _ => {}
        }
        true
    }

    fn moved(&self, at: Point, cx: &mut InputCx) -> bool {
        let far = cx.px(cx.look().size.window.drag_after);
        let now = self.around(at, cx);
        let (many, carries) = (self.many, self.carries);
        let hold = cx.state::<Hold>();
        let Some(from) = hold.from else {
            if self.files && cx.one_click() {
                self.rest_at(at, cx);
            }
            return false;
        };
        if hold.pull == Pull::Nothing {
            if (at.x - hold.at.x).abs() + (at.y - hold.at.y).abs() < far {
                return true;
            }
            let out = hold.on_item && carries;
            hold.opens = None;
            hold.later = None;
            if out {
                hold.pull = Pull::Out;
                let group = self.places.span_at(from.y);
                *cx.state::<Taken>() = Taken { from, group };
                cx.tell(What::PickUp);
                return true;
            }
            if hold.on_item || !many {
                hold.from = None;
                return true;
            }
            hold.pull = Pull::Frame;
        }
        if hold.pull != Pull::Frame {
            return true;
        }
        (hold.at, hold.now) = (at, now);
        let before = hold.before.clone();
        let touched = self.touched(frame(from, now), cx);
        let next: Selection = before.rows().chain(touched).collect();
        if next.rows().ne(self.selection.rows()) {
            cx.tell(What::Select(next));
        }
        self.scroll_at_edge(at, 0, cx);
        true
    }

    /// Where one click opens an item, pointing at it selects it. Only after a moment, so that the way to another one doesn't
    /// select all in between, and only in the window that is used, because what is selected elsewhere may still be needed.
    fn rest_at(&self, at: Point, cx: &mut InputCx) {
        let item = Items::inside(at, cx).and_then(|place| self.at(place, cx));
        if std::mem::replace(&mut cx.state::<Rests>().0, item) != item && item.is_some() {
            cx.wake_after(RESTING);
        }
    }

    /// Goes on by itself while the pointer is beyond what shows, or nearer to its edge than `near`.
    fn scroll_at_edge(&self, at: Point, near: i32, cx: &mut InputCx) {
        let shows = cx.shows();
        // Slower near the edge, but never slower than a third of a line.
        let least = (self.places.pitch() / 3).max(1);
        let beyond = |at: i32, from: i32, to: i32| {
            let by = if at < from + near {
                at - from - near
            } else if at > to - near {
                at - to + near
            } else {
                0
            };
            by.signum() * by.abs().max(least)
        };
        let by = Point::new(
            beyond(at.x, shows.x, shows.right()),
            beyond(at.y, shows.y, shows.bottom()),
        );
        let can = cx.can_scroll_by(by);
        if can != Point::default() {
            cx.scroll_by(can.x, can.y);
            cx.wake_after(SCROLLING);
        }
    }

    fn typed(&self, text: &str, cx: &mut InputCx) {
        let typing = cx.state::<Typing>();
        typing.0.push_str(text);
        let text = typing.0.clone();
        cx.tell(What::Typed(super::typed::Typed { text }));
        cx.wake_after(TYPING);
    }

    fn key(&self, press: &KeyPress, cx: &mut InputCx) -> bool {
        let count = self.places.count();
        let lead = self.selection.lead.filter(|item| *item < count);
        if press.is(Key::Escape) && cx.state::<Hold>().pull == Pull::Frame {
            let before = std::mem::take(cx.state::<Hold>()).before;
            if before != self.selection {
                cx.tell(What::Select(before));
            }
            return true;
        }
        if press.key == Key::Char('a') && press.mods == Mods::CTRL && self.many {
            cx.tell(What::Select(Selection::all(count)));
            return true;
        }
        if press.is(Key::Return) {
            // It ends a name, in a folder that opens here too.
            cx.state::<Typing>().0.clear();
            // Otherwise the default button of the window gets it.
            let opens = !press.repeat && !self.selection.is_empty();
            return match lead.filter(|_| opens) {
                Some(item) => {
                    cx.tell(What::Open(item));
                    true
                }
                None => false,
            };
        }
        if press.mods.alt || press.mods.logo {
            return false;
        }
        if press.key == Key::Char(' ')
            && let Some(lead) = lead
            && cx.state::<Typing>().0.is_empty()
        {
            if press.mods.ctrl && self.many {
                self.select(lead, Mods::CTRL, cx);
                return true;
            }
            if press.mods.is_none() && !self.selection.contains(lead) {
                self.select(lead, Mods::NONE, cx);
                return true;
            }
        }
        if self.typing
            && !press.mods.ctrl
            && let Some(text) = press.text.as_deref()
            && !text.is_empty()
            && !text.chars().any(char::is_control)
            && !(text == " " && cx.state::<Typing>().0.is_empty())
        {
            self.typed(text, cx);
            return true;
        }
        if let Some(branch) = self.branch
            && press.mods.is_none()
            && let Some(row) = lead
            && self.fold(press.key, row, branch, cx)
        {
            return true;
        }
        match self.next(press, lead, count, cx) {
            Some(next) if self.many && press.mods == Mods::CTRL => {
                // Only the dotted line goes there. Space selects what it is around.
                let mut moved = self.selection.clone();
                moved.lead = Some(next);
                cx.tell(What::Select(moved));
                self.reveal(next, cx);
                true
            }
            Some(next) => {
                self.select(next, press.mods, cx);
                true
            }
            None => false,
        }
    }

    /// Left and right in a tree.
    fn fold(&self, key: Key, row: usize, branch: Lead, cx: &mut InputCx) -> bool {
        match (key, branch.open) {
            (Key::Right, Some(false)) => cx.tell(What::Expand { row, open: true }),
            (Key::Right, Some(true)) => {
                if row + 1 < self.places.count() {
                    self.select(row + 1, Mods::NONE, cx);
                }
            }
            (Key::Left, Some(true)) => cx.tell(What::Expand { row, open: false }),
            (Key::Left, _) => {
                if let Some(parent) = branch.parent {
                    self.select(parent, Mods::NONE, cx);
                }
            }
            (Key::Right, None) => {}
            _ => return false,
        }
        true
    }

    /// Where a key leads.
    fn next(
        &self,
        press: &KeyPress,
        lead: Option<usize>,
        count: usize,
        cx: &InputCx,
    ) -> Option<usize> {
        if count == 0 {
            return None;
        }
        let page = (cx.port().height - self.places.pitch()).max(1);
        let arrow = |across: i32, down: i32| match lead {
            Some(at) => Some(self.places.step(at, across, down).unwrap_or(at)),
            None => Some(if across + down > 0 { 0 } else { count - 1 }),
        };
        match press.key {
            Key::Up => arrow(0, -1),
            Key::Down => arrow(0, 1),
            Key::Left if self.is_grid() => arrow(-1, 0),
            Key::Right if self.is_grid() => arrow(1, 0),
            Key::PageUp | Key::PageDown if matches!(self.places.shape, Shape::Columns { .. }) => {
                let Shape::Columns { cell, down, .. } = self.places.shape else {
                    return None;
                };
                let page = (cx.port().width / cell.width).max(1) as usize * down;
                let lead = lead.unwrap_or(0);
                Some(match press.key {
                    Key::PageUp => lead.saturating_sub(page),
                    _ => (lead + page).min(count - 1),
                })
            }
            Key::PageUp => Some(lead.map_or(0, |at| self.places.far(at, -page))),
            Key::PageDown => Some(lead.map_or(0, |at| self.places.far(at, page))),
            Key::Home | Key::End => step(press, lead, count, 1),
            _ => None,
        }
    }

    fn drag_over(&self, at: Point, kinds: &[String], cx: &mut InputCx) -> bool {
        let kind = self
            .drops
            .kinds
            .iter()
            .find(|kind| kinds.contains(kind))
            .cloned();
        let over = Over {
            own: cx.is_own_drag(),
            fits: kind.is_some(),
        };
        *cx.state::<Over>() = over;
        // A place for its own items needs no form that anybody understands.
        let own = kinds.first().filter(|_| over.own && self.free.is_some());
        let Some(kind) = kind.or(own.cloned()) else {
            return false;
        };
        cx.state::<Hold>().at = at;
        let target = self.target(at, cx);
        *cx.state::<Target>() = target;
        let near = cx.px(cx.look().size.row);
        self.scroll_at_edge(at, near, cx);
        if target == Target::default() {
            return false;
        }
        cx.accept(kind);
        true
    }

    fn target(&self, at: Point, cx: &mut InputCx) -> Target {
        let Some(place) = Items::inside(at, cx) else {
            return Target::default();
        };
        let Over { own, fits } = *cx.state::<Over>();
        // Items can't be dropped into themselves.
        let takes = |item: &usize| {
            fits && self.drops.into.contains(item) && !(own && self.selection.contains(*item))
        };
        if let Some(item) = self.at(place, cx).filter(takes) {
            return Target {
                item: Some(item),
                group: self.places.span_of(item),
                here: true,
                place: false,
            };
        }
        let group = self.places.span_at(place.y);
        if own && self.free.is_some() && group == cx.state::<Taken>().group {
            return Target {
                here: true,
                place: true,
                ..Target::default()
            };
        }
        if !fits {
            return Target::default();
        }
        let takes = |group: &usize| self.drops.groups.get(*group).copied().unwrap_or(true);
        Target {
            item: None,
            group: group.filter(takes),
            here: group.is_none_or(|group| takes(&group)),
            place: false,
        }
    }

    /// Where the selected items are after they were moved from one place to another, in logical pixels from the corner
    /// of their group.
    fn moved_by(&self, from: Point, to: Point, scale: f32) -> Vec<(usize, (f32, f32))> {
        let logical = |px: i32| px.max(0) as f32 / scale;
        let moved = |item: usize| {
            let place = self.places.of(item)?;
            let corner = self.places.spans[self.places.span_of(item)?].inside - self.free?;
            Some((
                item,
                (
                    logical(place.x + to.x - from.x),
                    logical(place.y + to.y - from.y - corner),
                ),
            ))
        };
        self.selection.rows().filter_map(moved).collect()
    }

    fn drop_here(&self, at: Point, kind: &str, data: &[u8], copy: bool, cx: &mut InputCx) {
        let target = self.target(at, cx);
        *cx.state::<Target>() = Target::default();
        if target == Target::default() {
            return;
        }
        let place = self.around(at, cx);
        let scale = cx.scale();
        if target.place {
            let from = cx.state::<Taken>().from;
            cx.tell(What::Placed(self.moved_by(from, place, scale)));
            return;
        }
        cx.tell(What::Drop(Dropped {
            kind: kind.to_string(),
            data: data.to_vec(),
            row: target.item,
            group: target.group,
            at: (place.x as f32 / scale, place.y as f32 / scale),
            copy,
        }));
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

impl Control for Items {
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
        if self.tells_use && matches!(input, Input::Move { .. } | Input::Leave) {
            let over = !matches!(input, Input::Leave);
            if std::mem::replace(&mut cx.state::<Visited>().0, over) != over {
                cx.tell(What::Hover(over));
            }
        }
        match input {
            Input::Press { button, at, count } => self.press(*at, *button, *count, cx),
            Input::Move { at } => self.moved(*at, cx),
            Input::Leave => {
                cx.state::<Rests>().0 = None;
                false
            }
            Input::Release { inside, .. } => {
                let hold = std::mem::take(cx.state::<Hold>());
                if let Some(item) = hold.later {
                    self.select(item, Mods::NONE, cx);
                }
                if let Some(item) = hold.opens.filter(|_| *inside) {
                    cx.tell(What::Open(item));
                }
                true
            }
            Input::Lost => {
                *cx.state::<Hold>() = Hold::default();
                true
            }
            // A field or a switch in a row has keys of its own.
            Input::Key(press) if cx.is_focused() => self.key(press, cx),
            Input::Wake => {
                cx.state::<Typing>().0.clear();
                // Whoever holds Ctrl or Shift is picking several, and rests on the next one before the click.
                let rests = cx
                    .state::<Rests>()
                    .0
                    .filter(|_| cx.window_is_active() && cx.mods().is_none());
                if let Some(item) = rests.filter(|item| !self.selection.contains(*item)) {
                    self.select(item, Mods::NONE, cx);
                }
                let hold = cx.state::<Hold>();
                let (at, pull) = (hold.at, hold.pull);
                if pull == Pull::Frame {
                    self.moved(at, cx);
                } else if *cx.state::<Target>() != Target::default() {
                    let target = self.target(at, cx);
                    *cx.state::<Target>() = target;
                    let near = cx.px(cx.look().size.row);
                    self.scroll_at_edge(at, near, cx);
                }
                true
            }
            Input::Blur if self.tells_use => {
                cx.tell(What::Leave);
                true
            }
            Input::DragOver { at, kinds } => self.drag_over(*at, kinds, cx),
            Input::DragLeave => {
                *cx.state::<Target>() = Target::default();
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
        let hold = cx.state::<Hold>();
        let pulled = (hold.pull == Pull::Frame)
            .then_some(hold.from)
            .flatten()
            .map(|from| frame(from, hold.now));
        let target = *cx.state::<Target>();
        // What moves within its group hangs on the pointer, and that says enough.
        if pulled.is_none() && (target == Target::default() || target.place) {
            // The selected item shows where the keyboard is. Without one, the list itself has to.
            if cx.mood().shows_focus && self.selection.is_empty() {
                // Inside of the two lines around a list.
                let place = cx.rect().inset(cx.px(2.0));
                cx.focus_ring(Part::Focus, place);
            }
            return;
        }
        let (shows, Point { x: dx, y: dy }) = cx.content();
        cx.clip(shows);
        let line = Dots {
            color: cx.look.color(Paint::Ink),
            inset: 0.0,
        };
        if let Some(frame) = pulled {
            cx.dots(line, frame.translate(dx, dy));
            return;
        }
        // An item that takes it looks selected, see `dropping`. All of the list needs no sign, a group does.
        let several = self.places.spans.len() > 1 && target.item.is_none();
        if let Some(group) = target.group.filter(|_| several) {
            let span = self.places.spans[group];
            let last = group + 1 == self.places.spans.len();
            let bottom = if last {
                shows.bottom().max(span.bottom + dy)
            } else {
                span.bottom + dy
            };
            let place = Rect::from_edges(shows.x, span.top + dy, shows.right(), bottom);
            cx.dots(line, place);
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn has_focus_ring(&self) -> bool {
        false
    }

    /// What is in it is clicked.
    fn interactive(&self) -> bool {
        false
    }

    fn actions(&self) -> &'static [&'static str] {
        &["scroll-into-view"]
    }

    fn place_of(&self, item: usize, _: &mut MeasureCx) -> Option<(i32, i32)> {
        self.shown_with(item)
    }

    fn place_across(&self, item: usize) -> Option<(i32, i32)> {
        let place = self.places.of(item).filter(|_| self.is_grid())?;
        // The first ones with what is beside them.
        let from = if place.x < place.width / 4 {
            0
        } else {
            place.x
        };
        Some((from, place.right() - from))
    }

    fn describe(&self, node: &mut accesskit::Node) {
        node.set_size_of_set(self.places.count());
        if self.many {
            node.set_multiselectable();
        }
    }
}

/// Small icons below each other, and then in the next column. `room` is what the view has without its bars.
pub(super) fn columns(size: [f32; 2], count: usize, cx: &ViewCx, room: Size) -> Shape {
    let cell = Size::new(cx.px(size[0]).max(1), cx.px(size[1]).max(1));
    let [above, left] = cx.look().size.cells.small_padding.map(|side| cx.px(side));
    let fit = |height: i32| ((height - 2 * above) / cell.height).max(1) as usize;
    let mut down = fit(room.height);
    if left + count.div_ceil(down) as i32 * cell.width > room.width {
        // The bar below takes some of the room.
        down = fit(room.height - cx.px(cx.look().size.scroll.width));
    }
    Shape::Columns { cell, left, down }
}

/// How many cells of this width fit beside each other. For [`Icons`](crate::Icons).
pub(super) fn cells(size: [f32; 2], look: &Look, width: i32, px: impl Fn(f32) -> i32) -> Shape {
    let cell = Size::new(px(size[0]), px(size[1]));
    let gap = Size::ZERO;
    let sizes = &look.size.cells;
    let left = px(if size[1] == sizes.cell[1] {
        sizes.padding[1]
    } else {
        sizes.small_padding[1]
    });
    Shape::Cells {
        cell,
        gap,
        left,
        across: Places::across(width, left, cell.width, gap.width),
    }
}
