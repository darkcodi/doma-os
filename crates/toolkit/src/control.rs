//! What a kind of control can do. A new kind is one type with this trait, in a file of its own: nothing else
//! has to know it, and an app can have kinds of its own.

use std::{any::Any, fmt::Debug, time::Duration};

use doma_desktop::Clicks;

use crate::{
    app::{Menu, MenuItem},
    art::Art,
    draw::DrawCx,
    event::{Key, KeyPress, Mods, MouseButton, What},
    geometry::{Point, Rect, Size},
    layout::Scrolled,
    look::{Look, Part, Type},
    memory::{Keep, Memory},
    style::Lay,
    text::{TextEngine, TextLayout, TextSpec},
    view::View,
};

/// A kind of control: how it is measured and drawn, and what input does to it.
///
/// It is plain data that the app makes anew each time in [`App::view`](crate::App::view). What a control has to
/// remember in between, such as where a list is scrolled to, goes through [`InputCx::state`] or [`InputCx::kept`].
///
/// Only `#[derive(Debug, PartialEq)]` is needed besides the methods.
pub trait Control: Debug + Same + 'static {
    /// Sizes and distances of this kind of control. What the app says wins.
    fn lay(&self, view: &View, look: &Look) -> Lay {
        let _ = (view, look);
        Lay::default()
    }

    /// The box from the look file that is drawn behind it, in the state it is in. What the app says wins.
    fn surface(&self, view: &View) -> Option<Part> {
        let _ = view;
        None
    }

    /// How large the content is. Not asked if there are children: then they decide.
    fn measure(&self, view: &View, space: Space, cx: &mut MeasureCx) -> Size {
        let _ = (view, space, cx);
        Size::ZERO
    }

    /// From its top to the line its text stands on, for rows that align by it.
    fn baseline(&self, view: &View, cx: &mut MeasureCx) -> Option<i32> {
        let _ = (view, cx);
        None
    }

    /// Draws the control over its surface and below its children.
    fn draw(&self, cx: &mut DrawCx) {
        let _ = cx;
    }

    /// Draws what is above the children.
    fn draw_over(&self, cx: &mut DrawCx) {
        let _ = cx;
    }

    /// Something happened to it. True if that was for this control. Otherwise its parent is asked.
    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        let _ = (input, cx);
        false
    }

    /// Whether it can have the keyboard.
    fn focusable(&self) -> bool {
        false
    }

    /// Whether a click on it, or in it, gives it the keyboard. Otherwise that goes to what is around it.
    fn focus_by_click(&self) -> bool {
        self.focusable()
    }

    /// Whether the ring around it shows as soon as it has the keyboard, and not only after `Tab`.
    fn always_shows_focus(&self) -> bool {
        false
    }

    /// Whether the toolkit draws the line around it that shows where the keyboard is. A list shows that in its rows.
    fn has_focus_ring(&self) -> bool {
        true
    }

    /// Whether it does something when clicked, so that it can look different under the pointer.
    fn interactive(&self) -> bool {
        self.focusable()
    }

    /// Whether it gets [`Input::KeyUp`] while it has the keyboard.
    fn hears_key_up(&self) -> bool {
        false
    }

    /// Whether it wants to know of every button that is let go while another one is still held, for what two buttons do
    /// together. Otherwise only the one that was pressed last counts.
    fn hears_all_buttons(&self) -> bool {
        false
    }

    /// The pointer over this control.
    fn cursor(&self) -> Cursor {
        Cursor::Default
    }

    /// The names of what a test or a screen reader can ask for besides what the toolkit knows itself:
    /// `click` if it is interactive, `focus`, and `show-context-menu`.
    fn actions(&self) -> &'static [&'static str] {
        &[]
    }

    /// Does one of its [`actions`](Control::actions).
    fn act(&self, action: &str, value: Option<&str>, cx: &mut InputCx) -> Result<(), Refusal> {
        let _ = (value, cx);
        Err(Refusal::unsupported(action))
    }

    /// What it says, if the app doesn't say it with [`View::value`]. Only asked for when somebody reads the window.
    fn value(&self) -> Option<String> {
        None
    }

    /// Adds what only this kind of control knows to its description for screen readers.
    fn describe(&self, node: &mut accesskit::Node) {
        let _ = node;
    }

    /// Where the item with this number is, measured from the top of the content: `(top, height)`. For lists.
    fn place_of(&self, item: usize, cx: &mut MeasureCx) -> Option<(i32, i32)> {
        let _ = (item, cx);
        None
    }

    /// The same from the left: `(left, width)`. For lists whose content is wider than they are.
    fn place_across(&self, item: usize) -> Option<(i32, i32)> {
        let _ = item;
        None
    }

    /// The menu this control opens, so that its shortcuts work while it is closed. For menu bars and drop-downs.
    fn menu(&self) -> Option<&Menu> {
        None
    }
}

/// Compares two controls of any kind. Every type with `PartialEq` has it.
pub trait Same {
    fn same(&self, other: &dyn Control) -> bool;
    fn as_any(&self) -> &dyn Any;
}

impl<T: PartialEq + Any> Same for T {
    fn same(&self, other: &dyn Control) -> bool {
        other
            .as_any()
            .downcast_ref::<T>()
            .is_some_and(|other| other == self)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// The room a control is measured for. Whole pixels of the picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Space {
    pub width: Room,
    pub height: Room,
}

/// How much there is in one direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Room {
    /// It will be exactly this large.
    Exactly(i32),
    /// It can be up to this large.
    AtMost(i32),
    /// As much as it wants.
    Any,
    /// As little as it can do with.
    Least,
}

impl Room {
    /// The most there is, if there is a limit.
    pub fn limit(self) -> Option<i32> {
        match self {
            Room::Exactly(px) | Room::AtMost(px) => Some(px),
            Room::Any => None,
            Room::Least => Some(0),
        }
    }
}

/// What a control needs to know to measure itself.
pub struct MeasureCx<'a> {
    pub look: &'a Look,
    pub(crate) texts: &'a mut TextEngine,
    pub(crate) art: &'a mut Art,
    pub(crate) scale: f32,
    pub(crate) text_style: Type,
}

impl MeasureCx<'_> {
    /// Physical pixels for logical ones, such as `cx.px(cx.look.size.button.padding)`. Never less than 1 for
    /// something that should show.
    pub fn px(&self, logical: f32) -> i32 {
        px(logical, self.scale)
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// The style that text here has if nobody says otherwise.
    pub fn text_style(&self) -> Type {
        self.text_style
    }

    /// The size a glyph was drawn for, in logical pixels.
    pub fn glyph_size(&mut self, name: &str) -> Option<(f32, f32)> {
        self.art.glyph_size(name)
    }

    /// The text, laid out. Asking again for the same costs nothing.
    pub fn text(&mut self, spec: &TextSpec) -> TextLayout {
        self.texts.layout(spec, self.look, self.scale)
    }
}

/// Whole pixels for a logical length.
pub fn px(logical: f32, scale: f32) -> i32 {
    let px = (logical * scale).round() as i32;
    if logical > 0.0 { px.max(1) } else { px }
}

/// How far below the top of a box something of this height begins, if it stands in the middle. All of it in physical pixels.
///
/// At 100%, an odd pixel is left over below, as in the design. At other scales, words that stand on one line at 100% have to
/// stay on one, whatever is around them: a label alone, or words in a field or a button. If each distance were rounded by
/// itself, some would end up a pixel off. So a box is moved by whatever is rounded for the words in it, and both cancel out.
pub fn middle(room: i32, height: i32, scale: f32) -> i32 {
    middle_with(room, height, scale, false).0
}

/// The same in a row that is itself half a logical pixel lower than its place says. Says that also about what it places.
pub(crate) fn middle_with(room: i32, height: i32, scale: f32, half: bool) -> (i32, bool) {
    let logical = |px: i32| (px as f32 / scale).round() as i32;
    let physical = |logical: i32| (logical as f32 * scale).round() as i32;
    let halves = logical(room) - logical(height) + i32::from(half);
    let words = ((logical(height) - LINE) / 2).max(0);
    let above = physical(halves.div_euclid(2) + words) - physical(words);
    (above, halves.rem_euclid(2) == 1)
}

/// How high a line of words in a control is, in logical pixels.
const LINE: i32 = 17;

/// The shape of the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
#[non_exhaustive]
pub enum Cursor {
    #[default]
    Default,
    Text,
    /// A link.
    Pointer,
    /// Points at a single pixel, to draw or to select there.
    Cross,
    Move,
    ResizeColumn,
    ResizeRow,
    /// From the upper left to the lower right corner.
    ResizeDown,
    /// From the lower left to the upper right corner.
    ResizeUp,
    NotAllowed,
    Wait,
}

/// Something that happened to a control. Places are in pixels from its own top left corner.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Input {
    /// The pointer came in or moved. Also sent while a button is held, wherever the pointer is.
    Move {
        at: Point,
    },
    /// The pointer went away.
    Leave,
    Press {
        button: MouseButton,
        at: Point,
        /// 2 for a double-click, 3 for a triple one.
        count: u32,
    },
    /// After a press that this control took.
    Release {
        button: MouseButton,
        at: Point,
        /// Whether the pointer is still over the control.
        inside: bool,
    },
    /// The press ended without a release, for example because the window went away.
    Lost,
    /// The wheel or two fingers, in pixels.
    Wheel {
        dx: i32,
        dy: i32,
        at: Point,
        /// Two fingers on a touchpad, and not a wheel.
        fingers: bool,
    },
    /// Two fingers move apart or together on a touchpad: what is under them becomes this many times as large. Below 1,
    /// smaller.
    Pinch {
        by: f64,
        at: Point,
    },
    Key(KeyPress),
    /// The key with this [`KeyPress::code`] was let go. Only a control that asked for [all keys](InputCx::all_keys) hears
    /// that, or one that [wants to](Control::hears_key_up). Keys that are still held when it gets [`Input::Blur`] are let go
    /// somewhere else.
    KeyUp(u32),
    /// `Return` or `Esc`, after no button of the window wanted it. A field tells the app then.
    Unused(KeyPress),
    /// It has the keyboard now.
    Focus,
    /// It doesn't have the keyboard any more.
    Blur,
    /// The clipboard, asked for with [`InputCx::paste`].
    Paste(String),
    /// An input method shows this text before it is final. The range is the cursor in it.
    Preedit {
        text: String,
        cursor: Option<(usize, usize)>,
    },
    /// An input method typed this, after deleting so many bytes before and after the cursor.
    Commit {
        text: String,
        delete_before: usize,
        delete_after: usize,
    },
    /// The time asked for with [`InputCx::wake_after`] is over.
    Wake,
    /// The next picture of the window is about to be drawn, as it asked with [`DrawCx::again`]. So much time has passed since it
    /// did.
    Again(Duration),
    /// The item with this number of a menu it opened was chosen. If it doesn't take this, the app is told.
    Chosen(usize),
    /// A menu it opened is gone.
    MenuClosed,
    /// Something is dragged over it. Take it with [`InputCx::accept`].
    DragOver {
        at: Point,
        kinds: Vec<String>,
    },
    DragLeave,
    /// Something it accepted was dropped.
    Drop {
        at: Point,
        kind: String,
        data: Vec<u8>,
        /// It stays where it comes from as well.
        copy: bool,
    },
}

/// Why a control doesn't do what a test asks for.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct Refusal {
    /// As in `doma_screens::protocol::Failure`: `disabled`, `unsupported`, `not-found`.
    pub code: &'static str,
    pub message: String,
}

impl Refusal {
    pub fn unsupported(action: &str) -> Refusal {
        Refusal {
            code: "unsupported",
            message: format!("This control can't do \"{action}\"."),
        }
    }

    pub fn new(code: &'static str, message: impl Into<String>) -> Refusal {
        Refusal {
            code,
            message: message.into(),
        }
    }
}

/// What a control asks for while it handles input. The host carries it out afterwards.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Ask {
    Tell(What),
    /// The control with this ID in the same window gets it instead.
    TellFor(String, What),
    Focus,
    FocusOn(String),
    OpenMenu {
        /// `None` asks the app.
        items: Option<Vec<MenuItem>>,
        at: MenuPlace,
    },
    /// The menu of another control, which knows its own.
    OpenMenuOf(String),
    CloseMenus,
    Copy(String),
    Paste,
    PasteMarked,
    /// See [`InputCx::reveal`].
    Reveal(Rect),
    ScrollBy {
        dx: i32,
        dy: i32,
    },
    Wake(Duration),
    Accept(String),
    TextArea(Option<TextArea>),
    AllKeys(bool),
}

/// Where a menu opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuPlace {
    /// With its corner here, in pixels from the control's corner. For context menus.
    At(Point),
    /// Below this part of the control, or above it if there is no room. For menu bars and drop-downs.
    Below(Rect),
    /// Beside this part. For submenus.
    Beside(Rect),
}

/// Tells an input method where the cursor is, so that it can show its choices there.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TextArea {
    /// The cursor, in pixels from the control's corner.
    pub cursor: Rect,
    /// The text around the cursor and the cursor's place in it.
    pub around: String,
    pub at: usize,
    pub password: bool,
}

/// What a control can do while it handles input.
pub struct InputCx<'a> {
    pub(crate) look: &'a Look,
    pub(crate) texts: &'a mut TextEngine,
    pub(crate) art: &'a mut Art,
    pub(crate) memory: &'a mut Memory,
    pub(crate) scale: f32,
    pub(crate) key: u64,
    pub(crate) id: &'a str,
    pub(crate) rect: Rect,
    pub(crate) mods: Mods,
    pub(crate) focused: bool,
    /// Its window is the one with the keyboard.
    pub(crate) active: bool,
    pub(crate) disabled: bool,
    pub(crate) text_style: Type,
    pub(crate) scrolled: Option<Scrolled>,
    /// For lists and icon views: the items that show, and where each can be pointed at, in the content.
    pub(crate) items: Vec<(usize, Rect)>,
    /// The control whose menu is open.
    pub(crate) menu_of: Option<&'a str>,
    /// What is dragged came out of this control.
    pub(crate) own_drag: bool,
    pub(crate) clicks: Clicks,
    pub(crate) asks: Vec<Ask>,
}

impl InputCx<'_> {
    /// Tells the app.
    pub fn tell(&mut self, what: What) {
        self.asks.push(Ask::Tell(what));
    }

    /// Tells the app in the name of another control of the window.
    pub fn tell_for(&mut self, id: impl Into<String>, what: What) {
        self.asks.push(Ask::TellFor(id.into(), what));
    }

    /// What this control remembers until its window closes. Changing it is enough to be drawn again.
    pub fn state<T: Default + 'static>(&mut self) -> &mut T {
        self.memory.state(self.key)
    }

    /// Like [`state`](InputCx::state), but still there after the app was stopped and started again.
    /// Needs an ID. What an older or newer version saved and this one can't read is ignored.
    pub fn kept<T: Keep>(&mut self) -> &mut T {
        self.memory.kept(self.key, self.id)
    }

    /// Where the control is, in pixels from the window's corner.
    pub fn rect(&self) -> Rect {
        self.rect
    }

    pub fn id(&self) -> &str {
        self.id
    }

    pub fn mods(&self) -> Mods {
        self.mods
    }

    pub fn is_focused(&self) -> bool {
        self.focused
    }

    /// Whether its window has the keyboard, whichever control it goes to.
    pub fn window_is_active(&self) -> bool {
        self.active
    }

    /// Whether the owner wants one click to open files and folders, and pointing at one to select it. Otherwise a double-click
    /// opens them. [`List`](crate::List) and [`Icons`](crate::Icons) do that by themselves if they show [files](crate::List::files).
    pub fn one_click(&self) -> bool {
        self.clicks.one_click
    }

    pub fn is_disabled(&self) -> bool {
        self.disabled
    }

    /// Takes the keyboard.
    pub fn focus(&mut self) {
        self.asks.push(Ask::Focus);
    }

    /// Gives the keyboard to another control of the window, such as the next radio button.
    pub fn focus_on(&mut self, id: impl Into<String>) {
        self.asks.push(Ask::FocusOn(id.into()));
    }

    /// Opens a menu. Choosing an item tells the app [`What::Activate`] with the item's ID and this control as target.
    pub fn open_menu(&mut self, items: Vec<MenuItem>, place: MenuPlace) {
        self.asks.push(Ask::OpenMenu {
            items: Some(items),
            at: place,
        });
    }

    /// Opens the menu of another control in its place, such as the next one in a menu bar.
    pub fn open_menu_of(&mut self, id: impl Into<String>) {
        self.asks.push(Ask::OpenMenuOf(id.into()));
    }

    /// The ID of the control whose menu is open now.
    pub fn menu_open_at(&self) -> Option<&str> {
        self.menu_of
    }

    /// Opens the menu that [`App::menu`](crate::App::menu) has for this control.
    pub fn open_own_menu(&mut self, place: MenuPlace) {
        self.asks.push(Ask::OpenMenu {
            items: None,
            at: place,
        });
    }

    pub fn close_menus(&mut self) {
        self.asks.push(Ask::CloseMenus);
    }

    pub fn copy(&mut self, text: impl Into<String>) {
        self.asks.push(Ask::Copy(text.into()));
    }

    /// Asks for the clipboard. It comes as [`Input::Paste`].
    pub fn paste(&mut self) {
        self.asks.push(Ask::Paste);
    }

    /// Asks for what is selected somewhere, in this program or another one, which is what the middle button pastes. It comes
    /// as [`Input::Paste`], and nothing comes if nothing is selected.
    pub fn paste_marked(&mut self) {
        self.asks.push(Ask::PasteMarked);
    }

    /// The place in the whole content, for a control that scrolls its own. `None` where no content is.
    pub fn in_content(&self, at: Point) -> Option<Point> {
        let scrolled = self.scrolled?;
        let port = scrolled.port.translate(-self.rect.x, -self.rect.y);
        port.contains(at)
            .then(|| Point::new(at.x - port.x + scrolled.at.x, at.y - port.y + scrolled.at.y))
    }

    /// Whether it scrolls its own content.
    pub fn scrolls(&self) -> bool {
        self.scrolled.is_some()
    }

    /// Where the content begins, from the control's own corner. Above it if it is scrolled down.
    pub fn content_origin(&self) -> Point {
        self.scrolled.map_or(Point::default(), |scrolled| {
            Point::new(
                scrolled.port.x - self.rect.x - scrolled.at.x,
                scrolled.port.y - self.rect.y - scrolled.at.y,
            )
        })
    }

    /// The part of the control that shows content, from its own corner.
    pub fn shows(&self) -> Rect {
        let port = self.scrolled.map_or(self.rect, |scrolled| scrolled.port);
        port.translate(-self.rect.x, -self.rect.y)
    }

    /// How much of this way its content can still be scrolled, to the right and down.
    pub fn can_scroll_by(&self, by: Point) -> Point {
        self.scrolled.map_or(Point::default(), |scrolled| {
            let (at, most) = (scrolled.at, scrolled.most());
            Point::new(
                (at.x + by.x).clamp(0, most.x) - at.x,
                (at.y + by.y).clamp(0, most.y) - at.y,
            )
        })
    }

    /// How much of the content shows at once.
    pub fn port(&self) -> Size {
        self.scrolled
            .map_or(self.rect.size(), |scrolled| scrolled.port.size())
    }

    /// Scrolls until this part of the content shows, for a control that scrolls its own. Any other control scrolls the
    /// view around it until this part of itself shows, in pixels from its own corner.
    pub fn reveal(&mut self, part: Rect) {
        self.asks.push(Ask::Reveal(part));
    }

    /// Scrolls the nearest scroll view around it, or itself.
    pub fn scroll_by(&mut self, dx: i32, dy: i32) {
        self.asks.push(Ask::ScrollBy { dx, dy });
    }

    /// Sends [`Input::Wake`] once, after this time. Asking again replaces the earlier wish.
    pub fn wake_after(&mut self, time: Duration) {
        self.asks.push(Ask::Wake(time));
    }

    /// Whether what is dragged at the moment came out of this control.
    pub fn is_own_drag(&self) -> bool {
        self.own_drag
    }

    /// Would take what is dragged over it, in this form.
    pub fn accept(&mut self, kind: impl Into<String>) {
        self.asks.push(Ask::Accept(kind.into()));
    }

    /// Turns input methods on, and says where the cursor is. `None` turns them off.
    pub fn text_area(&mut self, area: Option<TextArea>) {
        self.asks.push(Ask::TextArea(area));
    }

    /// Asks the compositor for every key, also those that belong to the desktop such as `Super+E`. For recording a
    /// shortcut. Give them back as soon as possible.
    pub fn all_keys(&mut self, all: bool) {
        self.asks.push(Ask::AllKeys(all));
    }

    /// For questions about sizes and text.
    pub fn measure(&mut self) -> MeasureCx<'_> {
        MeasureCx {
            look: self.look,
            texts: self.texts,
            art: self.art,
            scale: self.scale,
            text_style: self.text_style,
        }
    }

    pub fn look(&self) -> &Look {
        self.look
    }

    pub fn px(&self, logical: f32) -> i32 {
        px(logical, self.scale)
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }
}

/// What most controls do with input: they are used by a click that ends over them, by `Return` and by `Space`.
/// Returns whether the input was for the control, and calls `used` when it was used.
pub fn click(input: &Input, cx: &mut InputCx, used: impl FnOnce(&mut InputCx)) -> bool {
    match input {
        Input::Press {
            button: MouseButton::Left,
            ..
        } => true,
        Input::Release {
            button: MouseButton::Left,
            inside,
            ..
        } => {
            if *inside {
                used(cx);
            }
            true
        }
        Input::Key(press) if press.uses() && !press.repeat => {
            used(cx);
            true
        }
        // A key that is held shouldn't fall through to something else.
        Input::Key(press) if press.uses() => true,
        _ => false,
    }
}

/// The step that a key makes in a list of `count` things, `page` at a time.
pub fn step(press: &KeyPress, from: Option<usize>, count: usize, page: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    let page = page.max(1);
    Some(match (press.key, from) {
        (Key::Down, None) | (Key::Home, _) => 0,
        (Key::Up, None) | (Key::End, _) => last,
        (Key::Down, Some(at)) => (at + 1).min(last),
        (Key::Up, Some(at)) => at.saturating_sub(1).min(last),
        (Key::PageDown, at) => (at.unwrap_or(0) + page).min(last),
        (Key::PageUp, at) => at.unwrap_or(last).saturating_sub(page),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A label is 16 high, words in a control are 17, a field is 21 and a button 23.
    #[test]
    fn words_that_stand_on_one_line_at_100_percent_do_at_every_scale() {
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            for row in [23.0, 25.0, 27.0, 61.0] {
                let high = |logical: f32| px(logical, scale);
                let label = middle(high(row), high(16.0), scale);
                for around in [17.0, 21.0, 23.0] {
                    let outside = middle(high(row), high(around), scale);
                    let words = outside + middle(high(around), high(17.0), scale);
                    assert_eq!(words, label, "{around} in a row of {row} at {scale}");
                }
            }
        }
    }

    #[test]
    fn nothing_is_rounded_at_100_percent() {
        for (room, height, above) in [
            (23, 16, 3),
            (22, 17, 2),
            (18, 17, 0),
            (16, 17, -1),
            (40, 24, 8),
        ] {
            assert_eq!(middle(room, height, 1.0), above);
        }
    }
}
