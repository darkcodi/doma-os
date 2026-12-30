//! The screen of a tab as a control: what the person types, points at and selects.

use std::{rc::Rc, sync::Arc, time::Duration};

use alacritty_terminal::term::TermMode;
use doma_toolkit::*;
use serde::{Deserialize, Serialize};

use crate::{
    links::{Link, Target},
    mouse::{self, Way},
    screen::{Cursor as Shape, Shown},
    session::{Marks, Session, Spot},
};

/// What the app has to know of. Everything else went to the program already.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Did {
    /// Something was typed.
    Typed,
    /// Something is selected, or nothing any more.
    Marked,
    /// Selecting is over.
    MarkedAll,
    /// The pointer is over another link, or `Ctrl` is held or not any more.
    Link(bool),
    /// The link under the pointer was clicked.
    Open,
    /// The program has ended, and the person has read what it said.
    Close,
    /// Larger letters, or smaller ones.
    Zoom(i32),
    /// The program has the keyboard now, or not any more.
    Focus(bool),
}

/// Where the cells are, in pixels from the corner of the content.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Raster {
    pub size: CellSize,
    pub left: i32,
    pub top: i32,
}

#[derive(Debug)]
pub struct Pane {
    pub tab: Rc<Session>,
    pub rows: Vec<Arc<CellRow>>,
    pub shown: Shown,
    pub raster: Raster,
    /// All rows, with those that are kept.
    pub total: usize,
    /// The link under the pointer opens with a click.
    pub opens: bool,
    /// Keys that belong to the window.
    pub ours: Rc<[Shortcut]>,
    /// A red line above it says so.
    pub is_root: bool,
}

impl PartialEq for Pane {
    fn eq(&self, other: &Pane) -> bool {
        Rc::ptr_eq(&self.tab, &other.tab)
            && self.rows == other.rows
            && (
                &self.shown,
                self.raster,
                self.total,
                self.opens,
                self.is_root,
            ) == (
                &other.shown,
                other.raster,
                other.total,
                other.opens,
                other.is_root,
            )
    }
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Session({})", self.number)
    }
}

/// What the pointer is doing.
#[derive(Default)]
struct Hand {
    at: Option<Spot>,
    /// Where it was last, from the corner of the control.
    place: Point,
    doing: Doing,
    /// Whether it waits to scroll on.
    waits: bool,
    /// How far the wheel turned that was less than a step.
    rest: (i32, i32),
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Doing {
    #[default]
    Nothing,
    Marking,
    /// The program hears of this button.
    Telling(MouseButton),
    Opening,
}

/// While something is selected and the pointer is beyond the edge, lines come in this often.
const SCROLL_EVERY: Duration = Duration::from_millis(40);

fn tell(cx: &mut InputCx, did: Did) {
    if let Ok(did) = serde_json::to_value(did) {
        cx.tell(What::Custom(did));
    }
}

/// The cursor or a part of it, over its cell. A block is a cell of its own color, and not on top of it.
pub fn cursor(shape: Shape, cell: Rect, thick: i32) -> Vec<Rect> {
    let Rect {
        x,
        y,
        width,
        height,
    } = cell;
    match shape {
        Shape::Block => Vec::new(),
        Shape::Bar => vec![Rect::new(x, y, 2 * thick, height)],
        Shape::Line => vec![Rect::new(x, y + height - 2 * thick, width, 2 * thick)],
        Shape::Frame => vec![
            Rect::new(x, y, width, thick),
            Rect::new(x, y + height - thick, width, thick),
            Rect::new(x, y + thick, thick, height - 2 * thick),
            Rect::new(x + width - thick, y + thick, thick, height - 2 * thick),
        ],
    }
}

impl Pane {
    /// The cell at this place of the control. Beyond the edge, the nearest one.
    fn spot(&self, at: Point, cx: &InputCx) -> Spot {
        let from = cx.content_origin();
        let Raster { size, left, top } = self.raster;
        let x = (at.x - from.x - left).max(0);
        let row = (at.y - from.y - top).max(0) / size.high;
        let row = (row as usize).min(self.total.saturating_sub(1));
        (row, (x / size.wide) as usize, x % size.wide > size.wide / 2)
    }

    /// Whether the program gets the mouse. With `Shift`, the person has it in any case.
    fn is_told(&self, cx: &InputCx) -> bool {
        !cx.mods().shift && self.tab.mode().intersects(TermMode::MOUSE_MODE)
    }

    fn key(&self, press: &KeyPress, cx: &mut InputCx) -> bool {
        if self.ours.iter().any(|own| own.matches(press)) {
            return false;
        }
        let more = Mods {
            shift: false,
            ..press.mods
        } == Mods::CTRL;
        match press.key {
            Key::Insert if press.mods == Mods::SHIFT => {
                cx.paste();
                return true;
            }
            Key::Insert if press.mods == Mods::CTRL && self.tab.has_marked() => {
                cx.copy(self.tab.marked().unwrap_or_default());
                return true;
            }
            Key::Return | Key::Escape if self.tab.is_over() => {
                tell(cx, Did::Close);
                return true;
            }
            // The key with the plus, which is `=` without Shift on many keyboards.
            Key::Char('+' | '=') if more => return self.zoom(1, cx),
            Key::Char('-' | '_') if more && !press.mods.shift => return self.zoom(-1, cx),
            Key::PageUp | Key::PageDown | Key::Home | Key::End
                if press.mods == Mods::SHIFT && !self.tab.mode().contains(TermMode::ALT_SCREEN) =>
            {
                let high = self.raster.size.high;
                let page = (cx.port().height / high - 1).max(1) * high;
                let far = match press.key {
                    Key::PageUp => -page,
                    Key::PageDown => page,
                    Key::Home => -i32::MAX / 2,
                    _ => i32::MAX / 2,
                };
                cx.scroll_by(0, far);
                return true;
            }
            _ => {}
        }
        if press.key == Key::Modifier {
            self.hover(press.mods.ctrl, cx);
        }
        let sent = self.tab.press(press);
        if sent && press.key != Key::Modifier {
            self.typed(cx);
        }
        sent || press.key == Key::Modifier
    }

    fn zoom(&self, by: i32, cx: &mut InputCx) -> bool {
        tell(cx, Did::Zoom(by));
        true
    }

    /// Whoever types looks at the newest line, and nothing is selected any more.
    fn typed(&self, cx: &mut InputCx) {
        let (up, marked) = (self.tab.go_to_end(), self.tab.unmark());
        if up || marked {
            tell(cx, Did::Marked);
        }
        tell(cx, Did::Typed);
        self.place_method(cx);
    }

    /// Tells an input method where the cursor is, so that its choices show there.
    fn place_method(&self, cx: &mut InputCx) {
        let Raster { size, left, top } = self.raster;
        let from = cx.content_origin();
        let cursor = self.shown.cursor.map_or(Rect::EMPTY, |(row, column, _)| {
            let (x, y) = (
                left + column as i32 * size.wide,
                top + row as i32 * size.high,
            );
            Rect::new(from.x + x, from.y + y, size.wide, size.high)
        });
        cx.text_area(Some(TextArea {
            cursor,
            ..TextArea::default()
        }));
    }

    /// Finds out whether the pointer is over a link.
    fn hover(&self, ctrl: bool, cx: &mut InputCx) {
        let spot = cx.state::<Hand>().at;
        let link: Option<Link> = spot.and_then(|spot| self.tab.link_at(spot));
        let differs = *self.tab.link.borrow() != link || ctrl != self.opens;
        let any = link.is_some() || self.tab.link.borrow().is_some();
        self.tab.link.replace(link);
        if differs && any {
            tell(cx, Did::Link(ctrl));
        }
    }

    fn pressed(&self, button: MouseButton, at: Point, count: u32, cx: &mut InputCx) -> bool {
        cx.focus();
        let (spot, mods) = (self.spot(at, cx), cx.mods());
        cx.state::<Hand>().place = at;
        if button == MouseButton::Left && mods.ctrl {
            let target = || {
                self.tab
                    .link
                    .borrow()
                    .as_ref()
                    .map(|link| link.target.clone())
            };
            let shown = target();
            self.hover(true, cx);
            if let Some(now) = target() {
                // A program can put another address there between the look and the click. Then that one is shown first.
                if matches!(now, Target::Perhaps(_)) || shown == Some(now) {
                    cx.state::<Hand>().doing = Doing::Opening;
                }
                return true;
            }
        }
        if self.is_told(cx) && self.tab.point(mouse::Did::Press(button), spot, mods) {
            cx.state::<Hand>().doing = Doing::Telling(button);
            return true;
        }
        match button {
            MouseButton::Left => {
                let marks = match count {
                    1 if mods.alt => Marks::Block,
                    1 => Marks::Letters,
                    2 => Marks::Words,
                    _ => Marks::Lines,
                };
                if mods.shift && count == 1 && self.tab.has_marked() {
                    self.tab.mark_to(spot);
                } else {
                    self.tab.mark(spot, marks);
                }
                cx.state::<Hand>().doing = Doing::Marking;
                tell(cx, Did::Marked);
                true
            }
            MouseButton::Middle => {
                cx.paste_marked();
                true
            }
            // The menu opens.
            // The others never come here.
            MouseButton::Right | MouseButton::Back | MouseButton::Forward => false,
        }
    }

    fn moved(&self, at: Point, cx: &mut InputCx) {
        let spot = self.spot(at, cx);
        let mods = cx.mods();
        let hand = cx.state::<Hand>();
        hand.place = at;
        let is_new = hand.at.map(|(row, column, _)| (row, column)) != Some((spot.0, spot.1));
        let same_side = hand.at == Some(spot);
        hand.at = Some(spot);
        match hand.doing {
            Doing::Marking if !same_side => {
                self.tab.mark_to(spot);
                tell(cx, Did::Marked);
                self.scroll_on(cx);
            }
            Doing::Marking => self.scroll_on(cx),
            Doing::Telling(button) if is_new => {
                self.tab.point(mouse::Did::Move(Some(button)), spot, mods);
            }
            Doing::Nothing if is_new => {
                if self.is_told(cx) {
                    self.tab.point(mouse::Did::Move(None), spot, mods);
                }
                self.hover(mods.ctrl, cx);
            }
            _ => {}
        }
    }

    /// Whoever selects beyond the edge wants what comes there.
    fn scroll_on(&self, cx: &mut InputCx) {
        let shows = cx.shows();
        let hand = cx.state::<Hand>();
        let y = hand.place.y;
        let beyond = if y < shows.y {
            y - shows.y
        } else {
            (y - shows.bottom()).max(0)
        };
        if beyond == 0 || hand.waits {
            return;
        }
        hand.waits = true;
        cx.wake_after(SCROLL_EVERY);
    }

    fn wake(&self, cx: &mut InputCx) {
        let shows = cx.shows();
        let hand = cx.state::<Hand>();
        hand.waits = false;
        if hand.doing != Doing::Marking {
            return;
        }
        let (y, high) = (hand.place.y, self.raster.size.high);
        let place = hand.place;
        // The further away, the faster.
        let lines = match y {
            y if y < shows.y => (y - shows.y) / high - 1,
            y if y >= shows.bottom() => (y - shows.bottom()) / high + 1,
            _ => return,
        };
        cx.scroll_by(0, lines.clamp(-10, 10) * high);
        // The edge has other lines after the next picture. Until then, this is the nearest one.
        self.tab.mark_to(self.spot(place, cx));
        tell(cx, Did::Marked);
        self.scroll_on(cx);
    }

    fn released(&self, button: MouseButton, at: Point, cx: &mut InputCx) {
        let (spot, mods) = (self.spot(at, cx), cx.mods());
        match std::mem::take(&mut cx.state::<Hand>().doing) {
            Doing::Telling(own) if own == button => {
                self.tab.point(mouse::Did::LetGo(button), spot, mods);
            }
            Doing::Marking if button == MouseButton::Left => tell(cx, Did::MarkedAll),
            Doing::Opening if button == MouseButton::Left => {
                // It may have moved in between, because more was written.
                let there = self.tab.link_at(spot).map(|link| link.target);
                let link = self.tab.link.borrow().clone().map(|link| link.target);
                let is_it = match (&there, &link) {
                    (Some(Target::Perhaps(_)), Some(Target::File(_))) => true,
                    (there, link) => there.is_some() && there == link,
                };
                if is_it {
                    tell(cx, Did::Open);
                }
            }
            other => cx.state::<Hand>().doing = other,
        }
    }

    fn wheel(&self, (dx, dy): (i32, i32), at: Point, cx: &mut InputCx) -> bool {
        let mods = cx.mods();
        // With Shift, the wheel goes across. There is nothing to see there, so it is a wheel for the person.
        let (dx, dy) = if mods.shift && dy == 0 {
            (0, dx)
        } else {
            (dx, dy)
        };
        let notch = cx.px(cx.look().size.row * 3.0).max(1);
        let mode = self.tab.mode();
        let told = !mods.shift && mode.intersects(TermMode::MOUSE_MODE);
        let arrows =
            !mods.shift && mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL);
        if !(told || arrows || mods.ctrl) {
            if mods.shift {
                let lines = (f64::from(dy) / f64::from(notch) * 3.0).round() as i32;
                cx.scroll_by(0, lines * self.raster.size.high);
            }
            return mods.shift;
        }
        // Three lines for each step of the wheel, as everywhere.
        let step = if told || mods.ctrl { notch } else { notch / 3 };
        let rest = &mut cx.state::<Hand>().rest;
        let (across, down) = (rest.0 + dx, rest.1 + dy);
        *rest = (across % step, down % step);
        let (across, down) = (across / step, down / step);
        if mods.ctrl {
            return down == 0 || self.zoom(-down.signum(), cx);
        }
        let ways = [
            (down, Way::Up, Way::Down, Key::Up, Key::Down),
            (across, Way::Left, Way::Right, Key::Left, Key::Right),
        ];
        let spot = self.spot(at, cx);
        for (count, back, on, key_back, key_on) in ways {
            // Fingers can send a lot at once, and no program needs all of it.
            for _ in 0..count.unsigned_abs().min(20) {
                let is_back = count < 0;
                if told {
                    let way = if is_back { back } else { on };
                    self.tab.point(mouse::Did::Wheel(way), spot, mods);
                } else {
                    let key = if is_back { key_back } else { key_on };
                    self.tab.press(&KeyPress::new(key, Mods::NONE));
                }
            }
        }
        true
    }
}

impl Control for Pane {
    fn draw(&self, cx: &mut DrawCx) {
        let (port, _) = cx.content();
        cx.fill(port, self.shown.ground);
    }

    /// The line takes the place of the edge and of the room above the first row. So nothing moves, and no program hears of
    /// another size, whenever `sudo` begins and ends.
    fn draw_over(&self, cx: &mut DrawCx) {
        if !self.is_root {
            return;
        }
        let (rect, line) = (cx.rect(), cx.px(1.0));
        let red = Rect::new(
            rect.x,
            rect.y,
            rect.width,
            cx.px(cx.look.size.terminal.root),
        );
        cx.fill(red, cx.color(Paint::Root));
        let edge = Rect::new(rect.x + line, red.bottom(), rect.width - 2 * line, line);
        cx.fill(edge, cx.color(Paint::Dark));
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        match input {
            Input::Key(press) => return self.key(press, cx),
            Input::KeyUp(code) => {
                self.tab.let_go(*code, cx.mods());
                // Both keys with Ctrl, as Linux numbers them.
                if matches!(code, 29 | 97) {
                    self.hover(false, cx);
                }
            }
            Input::Commit { text, .. } => {
                self.tab.unfinished.borrow_mut().clear();
                self.tab.write(text);
                self.typed(cx);
            }
            Input::Preedit { text, .. } => {
                self.tab.unfinished.replace(text.clone());
                self.typed(cx);
            }
            Input::Focus => {
                self.tab.focus(true);
                self.place_method(cx);
                tell(cx, Did::Focus(true));
            }
            Input::Blur => {
                self.tab.focus(false);
                self.tab.unfinished.borrow_mut().clear();
                cx.text_area(None);
                tell(cx, Did::Focus(false));
            }
            Input::Press { button, at, count } => return self.pressed(*button, *at, *count, cx),
            Input::Move { at } => self.moved(*at, cx),
            Input::Release { button, at, .. } => self.released(*button, *at, cx),
            Input::Lost => cx.state::<Hand>().doing = Doing::Nothing,
            Input::Leave => {
                cx.state::<Hand>().at = None;
                self.hover(false, cx);
            }
            Input::Wheel { dx, dy, at, .. } => return self.wheel((*dx, *dy), *at, cx),
            Input::Wake => self.wake(cx),
            Input::Paste(text) => cx.tell(What::Paste(text.clone())),
            _ => return false,
        }
        true
    }

    fn focusable(&self) -> bool {
        true
    }

    fn has_focus_ring(&self) -> bool {
        false
    }

    fn hears_key_up(&self) -> bool {
        true
    }

    fn cursor(&self) -> Cursor {
        if self.opens && self.tab.link.borrow().is_some() {
            Cursor::Pointer
        } else if self.shown.mode.intersects(TermMode::MOUSE_MODE) {
            Cursor::Default
        } else {
            Cursor::Text
        }
    }

    fn value(&self) -> Option<String> {
        Some(text_of(&self.rows))
    }

    /// Rows are counted from the oldest line that is kept.
    fn place_of(&self, item: usize, _: &mut MeasureCx) -> Option<(i32, i32)> {
        let high = self.raster.size.high;
        Some((self.raster.top + item as i32 * high, high))
    }
}
