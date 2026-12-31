//! Several pages in one window, behind tabs.

use accesskit::Role as Kit;

use crate::{
    control::{Control, Input, InputCx, MeasureCx, Refusal, Space, click},
    draw::DrawCx,
    event::{Key, Value, What},
    geometry::{Point, Rect, Size},
    look::{Look, Paint, Part, State, Type},
    review::Flaw,
    style::{Align, Lay, Len},
    text::TextSpec,
    view::View,
};

use super::Choice;

/// Pages behind tabs. Tells the app [`What::Change`] with [`Value::Choice`] and this ID. The page has 12 px of room
/// around it.
///
/// ```
/// use doma_toolkit::{tabs, text};
/// tabs("software.tabs", 0, ["Everything", "Installed"], text("The first page"));
/// ```
#[track_caller]
pub fn tabs<C: Into<Choice>>(
    id: impl Into<String>,
    chosen: usize,
    pages: impl IntoIterator<Item = C>,
    page: View,
) -> View {
    let id = id.into();
    let pages: Vec<Choice> = pages.into_iter().map(Into::into).collect();
    let ids: Vec<String> = pages
        .iter()
        .enumerate()
        .map(|(at, page)| page.id.clone().unwrap_or_else(|| format!("{id}.{at}")))
        .collect();
    let open: Vec<usize> = (0..pages.len()).filter(|at| !pages[*at].disabled).collect();
    let titles = pages.iter().enumerate().map(|(at, page)| {
        let place = open.iter().position(|other| *other == at).unwrap_or(0);
        let count = open.len().max(1);
        let next = |by: usize| {
            let at = open.get((place + by) % count).copied().unwrap_or(at);
            (at, ids[at].clone())
        };
        let tab = PageTab {
            strip: id.clone(),
            at,
            front: at == chosen,
            before: next(count - 1),
            after: next(1),
            beside_front: at == chosen + 1,
            open: None,
            sign: None,
        };
        View::of(ids[at].as_str(), Kit::Tab, tab)
            .name(page.text.as_str())
            .disabled(page.disabled)
            .selected(at == chosen)
    });
    let mut strip = crate::row(titles)
        .align(Align::Start)
        .id(id.as_str())
        .role(Kit::TabList)
        // The one in front is higher and wider than the others, and lies on them.
        .on_purpose(Flaw::Covered)
        .on_purpose(Flaw::Crooked)
        .on_purpose(Flaw::Ragged);
    strip.control = Some(std::rc::Rc::new(TabStrip));
    let mut page = crate::column([page.grow()])
        .id(format!("{id}.page"))
        .role(Kit::TabPanel)
        .name(pages.get(chosen).map_or("", |page| page.text.as_str()))
        .grow();
    page.control = Some(std::rc::Rc::new(PageBox));
    crate::column([strip, page]).min_height(0.0).grow()
}

/// A thing that is open behind a tab, such as a shell. See [`open_tabs`].
#[derive(Debug, Clone, PartialEq)]
pub struct OpenTab {
    pub id: String,
    pub text: String,
    /// Something happened in there that nobody has seen.
    pub marked: bool,
    /// What everybody should know who types in there.
    pub sign: Option<TabSign>,
}

/// A small drawing before the name of a tab.
#[derive(Debug, Clone, PartialEq)]
pub struct TabSign {
    pub glyph: &'static str,
    pub paint: Paint,
    /// The tooltip has it below the name.
    pub says: String,
}

impl TabSign {
    /// The sign and the name of the only thing that is open. It has no tab, and shows this at the end of its menu bar.
    #[track_caller]
    pub fn beside_menus(self, id: impl Into<String>, name: impl Into<String>) -> View {
        let name = name.into();
        let tooltip = format!("{name}\n{}", self.says);
        View::of(id, Kit::Label, SignedName(self.glyph, self.paint))
            .name(name)
            .surface(Part::MenuBar)
            .tooltip(tooltip)
            .on_purpose(Flaw::Shortened)
    }
}

/// How it is drawn, and in what color.
#[derive(Debug, Clone, PartialEq)]
struct SignedName(&'static str, Paint);

impl Control for SignedName {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let sizes = &look.size.menu;
        let px = |length: f32| Some(Len::Px(length));
        Lay {
            height: px(sizes.title),
            margin: [px(sizes.bar_top), px(sizes.title_padding), None, None],
            shrink: Some(0.0),
            max_width: px(look.size.sheet.tab_most),
            ..Lay::default()
        }
    }

    fn measure(&self, view: &View, _: Space, cx: &mut MeasureCx) -> Size {
        let size = cx
            .text(&TextSpec::new(view.name.as_str(), cx.text_style()))
            .size();
        let sign = cx.px(cx.look.size.sheet.tab_sign);
        Size::new(size.width + sign, size.height)
    }

    fn draw(&self, cx: &mut DrawCx) {
        let (rect, sign) = (cx.rect(), cx.px(cx.look.size.sheet.tab_sign));
        let room = (rect.width - sign).max(0);
        let name = TextSpec::new(cx.view().name.clone(), cx.text_style()).within(room);
        let name = cx.lay_out_as(&name);
        let at = Point::new(rect.x, cx.middle(rect, &name));
        let high = name.size().height;
        self.draw_sign(cx, at, high);
        cx.text(&name, Point::new(at.x + sign, at.y));
    }
}

impl SignedName {
    fn draw_sign(&self, cx: &mut DrawCx, at: Point, high: i32) {
        let width = cx.glyph_size(self.0).unwrap_or_default().0;
        let place = Rect::new(at.x, at.y, cx.px(width), high);
        cx.glyph(self.0, width, cx.color(self.1), place);
    }
}

/// Pages that the person opens and closes. They look like [`tabs`], and there is no room around the page. All tabs are
/// equally wide, and get narrower if there are many.
///
/// Tells the app with this ID: [`What::Change`] with [`Value::Choice`] for the one that should be in front, [`What::Part`]
/// for one to close, by its box or the middle button, and [`What::Move`] when one is pulled to another place.
#[track_caller]
pub fn open_tabs(
    id: impl Into<String>,
    chosen: usize,
    tabs: impl IntoIterator<Item = OpenTab>,
    page: View,
) -> View {
    let id = id.into();
    let tabs: Vec<OpenTab> = tabs.into_iter().collect();
    let count = tabs.len().max(1);
    let next = |at: usize| (at, tabs[at].id.clone());
    let titles = tabs.iter().enumerate().map(|(at, tab)| {
        let page = PageTab {
            strip: id.clone(),
            at,
            front: at == chosen,
            before: next((at + count - 1) % count),
            after: next((at + 1) % count),
            beside_front: at == chosen + 1,
            open: Some(tab.marked),
            sign: tab
                .sign
                .as_ref()
                .map(|sign| SignedName(sign.glyph, sign.paint)),
        };
        View::of(tab.id.as_str(), Kit::Tab, page)
            .name(tab.text.as_str())
            .value(if tab.marked { "marked" } else { "" })
            .tooltip(match &tab.sign {
                Some(sign) => format!("{}\n{}", tab.text, sign.says),
                None => tab.text.clone(),
            })
            .selected(at == chosen)
            // Little is left of the names of very many, and the tooltip has all of it.
            .on_purpose(Flaw::Shortened)
    });
    let mut strip = crate::row(titles)
        .align(Align::Start)
        .id(id.as_str())
        .role(Kit::TabList)
        // The one in front is higher and wider than the others, and lies on them.
        .on_purpose(Flaw::Covered)
        .on_purpose(Flaw::Crooked)
        .on_purpose(Flaw::Ragged);
    strip.control = Some(std::rc::Rc::new(TabStrip));
    // The last one is wider, too, when it is in front.
    strip.lay.padding[1] = Some(Len::Px(Look::built_in().size.sheet.tab_front));
    let page = crate::column([page.grow()])
        .id(format!("{id}.page"))
        .role(Kit::TabPanel)
        .name(tabs.get(chosen).map_or("", |tab| tab.text.as_str()))
        .min_height(0.0)
        .grow();
    crate::column([strip, page]).min_height(0.0).grow()
}

/// The upper edge of the page is drawn here, because the tab in front covers a part of it.
#[derive(Debug, PartialEq)]
struct TabStrip;

impl Control for TabStrip {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let sizes = &look.size.sheet;
        Lay {
            height: Some(Len::Px(sizes.tab_front + sizes.tab + 1.0)),
            padding: [None, None, None, Some(Len::Px(sizes.tabs_left))],
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn draw(&self, cx: &mut DrawCx) {
        let rect = cx.rect();
        let line = cx.px(1.0);
        let edge = Rect::new(rect.x, rect.bottom() - line, rect.width, line);
        cx.fill(edge, cx.color(Paint::Light));
        let corner = Rect::new(edge.right() - line, edge.y, line, line);
        cx.fill(corner, cx.color(Paint::Dark));
    }
}

/// The page below the tabs, without its upper edge.
#[derive(Debug, PartialEq)]
struct PageBox;

impl Control for PageBox {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let side = Some(Len::Px(look.size.sheet.page));
        Lay {
            padding: [Some(Len::Px(look.size.sheet.page - 1.0)), side, side, side],
            min_height: Some(Len::Px(0.0)),
            ..Lay::default()
        }
    }

    fn draw(&self, cx: &mut DrawCx) {
        let rect = cx.rect();
        let line = cx.px(1.0);
        let whole = Rect::from_edges(rect.x, rect.y - line, rect.right(), rect.bottom());
        cx.clip(rect);
        cx.surface_as(Part::Sheet, State::Rest, whole);
    }
}

/// One of the tabs above a page.
#[derive(Debug, Clone, PartialEq)]
struct PageTab {
    strip: String,
    at: usize,
    front: bool,
    before: (usize, String),
    after: (usize, String),
    /// The one in front covers the first pixels of it.
    beside_front: bool,
    /// It can be closed and moved, and may be marked.
    open: Option<bool>,
    sign: Option<SignedName>,
}

/// While the button is held on a tab.
#[derive(Default)]
struct Pulled {
    held: bool,
    /// The pointer is on the box that closes it.
    on_box: bool,
    pressed_box: bool,
}

impl PageTab {
    /// The box that closes it, from its corner.
    fn close_box(&self, size: Size, px: impl Fn(f32) -> i32, look: &Look) -> Option<Rect> {
        self.open?;
        let sizes = &look.size.sheet;
        // The name goes first if there is no room for both. The one in front can always be closed.
        if !self.front && size.width < px(sizes.tab_least * 1.7) {
            return None;
        }
        let side = px(sizes.tab_close);
        let more = if self.front { sizes.tab_front } else { 0.0 };
        let right = size.width - px(sizes.tab_padding / 2.0 + more);
        // In the middle of what all tabs have above the page.
        let high = px(sizes.tab + if self.front { sizes.tab_front } else { 0.0 });
        Some(Rect::new(
            right - side,
            (high - side) / 2 + px(1.0),
            side,
            side,
        ))
    }

    /// What a tab of something open does with the pointer. `None` if that is as for every tab.
    fn pull(&self, input: &Input, cx: &mut InputCx) -> Option<bool> {
        let size = cx.rect().size();
        let look = cx.look().clone();
        self.open?;
        // Without room for it, it is nowhere.
        let place = self.close_box(size, |length| cx.px(length), &look);
        let place = place.unwrap_or_default();
        match input {
            Input::Press {
                button: crate::MouseButton::Left,
                at,
                ..
            } => {
                let on_box = place.contains(*at);
                let pulled = cx.state::<Pulled>();
                (pulled.held, pulled.pressed_box) = (!on_box, on_box);
                on_box.then_some(true)
            }
            Input::Press {
                button: crate::MouseButton::Middle,
                ..
            } => {
                cx.tell_for(self.strip.clone(), What::Part(self.at));
                Some(true)
            }
            Input::Move { at } => {
                let pulled = cx.state::<Pulled>();
                pulled.on_box = place.contains(*at);
                // Past its own edge, it changes places with the one there. The pointer is over it again then.
                let to = match at.x {
                    x if x < 0 => self.at.checked_sub(1),
                    x if x > size.width => Some(self.at + 1),
                    _ => None,
                };
                if let Some(to) = to.filter(|_| pulled.held) {
                    let from = self.at;
                    cx.tell_for(self.strip.clone(), What::Move { from, to });
                }
                Some(true)
            }
            Input::Leave => {
                cx.state::<Pulled>().on_box = false;
                Some(true)
            }
            Input::Release { at, .. } => {
                let pulled = std::mem::take(cx.state::<Pulled>());
                if pulled.pressed_box && place.contains(*at) {
                    cx.tell_for(self.strip.clone(), What::Part(self.at));
                }
                Some(true)
            }
            Input::Lost => {
                *cx.state::<Pulled>() = Pulled::default();
                Some(true)
            }
            _ => None,
        }
    }

    fn choose(&self, at: usize, cx: &mut InputCx) {
        if !(self.front && at == self.at) {
            cx.tell_for(self.strip.clone(), What::Change(Value::Choice(at)));
        }
    }
}

impl Control for PageTab {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let sizes = &look.size.sheet;
        let px = |length: f32| Some(Len::Px(length));
        let more = if self.front { sizes.tab_front } else { 0.0 };
        // What is around the name of a narrow one is no reason to be wider.
        let is_narrow = self.open.is_some() && !self.front;
        let side = px(sizes.tab_padding + more).filter(|_| !is_narrow);
        Lay {
            height: px(if self.front {
                sizes.tab + sizes.tab_front + 1.0
            } else {
                sizes.tab
            }),
            padding: [None, side, None, side],
            margin: [px(sizes.tab_front - more), px(-more), None, px(-more)],
            shrink: Some(if self.open.is_some() { 1.0 } else { 0.0 }),
            // All of what is open is equally wide, so that the boxes stay where they are.
            width: self.open.and(px(sizes.tab_most + 2.0 * more)),
            // The one in front has room for its box. If there are very many, the others give way to it.
            min_width: self.open.and(px(if self.front {
                sizes.tab_least * 1.7
            } else {
                sizes.tab_least / 4.0
            })),
            ..Lay::default()
        }
    }

    fn measure(&self, view: &View, _: Space, cx: &mut MeasureCx) -> Size {
        cx.text(&TextSpec::new(view.name.as_str(), Type::Body))
            .size()
    }

    fn draw(&self, cx: &mut DrawCx) {
        let look = cx.look;
        let rect = cx.rect();
        let line = cx.px(1.0);
        if self.beside_front {
            let covered = cx.px(look.size.sheet.tab_front);
            cx.clip(Rect::from_edges(
                rect.x + covered,
                rect.y,
                rect.right(),
                rect.bottom(),
            ));
        }
        let (light, shadow, dark) = (
            cx.color(Paint::Light),
            cx.color(Paint::Shadow),
            cx.color(Paint::Dark),
        );
        let (left, right, top, bottom) = (rect.x, rect.right(), rect.y, rect.bottom());
        let face = look.surface(Part::SheetTab, State::Rest).fill.at(0.0);
        cx.fill(
            Rect::from_edges(left + line, top + line, right - line, bottom),
            face,
        );
        // The corners are cut by one pixel.
        cx.fill(
            Rect::from_edges(left, top + 2 * line, left + line, bottom),
            light,
        );
        cx.fill(Rect::new(left + line, top + line, line, line), light);
        cx.fill(
            Rect::from_edges(left + 2 * line, top, right - 2 * line, top + line),
            light,
        );
        cx.fill(Rect::new(right - 2 * line, top + line, line, line), dark);
        cx.fill(
            Rect::from_edges(right - 2 * line, top + 2 * line, right - line, bottom),
            shadow,
        );
        cx.fill(
            Rect::from_edges(right - line, top + 2 * line, right, bottom),
            dark,
        );
        let name = cx.view().name.clone();
        let more = if self.front {
            look.size.sheet.tab_front
        } else {
            0.0
        };
        let side = cx.px(look.size.sheet.tab_padding + more);
        let mut at = Point::new(left + side, top + cx.px(2.0));
        let mut spec = TextSpec::new(name, Type::Body);
        let place = self.close_box(rect.size(), |length| cx.px(length), look);
        // Without the box, the name may go closer to the edges, for one more letter.
        let near = cx.px(4.0);
        if self.open.is_some() && place.is_none() {
            at.x = left + near;
        }
        if let Some(sign) = &self.sign {
            let high = cx.lay_out("x").size().height;
            sign.draw_sign(cx, at, high);
            at.x += cx.px(look.size.sheet.tab_sign);
        }
        if self.open == Some(true) {
            let side = cx.px(look.size.sheet.tab_mark - 5.0);
            let y = at.y + (cx.lay_out("x").size().height - side) / 2;
            cx.fill(Rect::new(at.x, y, side, side), cx.color(Paint::Version));
            at.x += cx.px(look.size.sheet.tab_mark);
        }
        if self.open.is_some() && place.is_none() {
            let room = right - near - at.x;
            if room < 2 * near {
                return;
            }
            spec = spec.within(room);
        }
        if let Some(place) = place.map(|place| place.translate(rect.x, rect.y)) {
            let pulled = cx.state::<Pulled>();
            let (over, down) = (pulled.on_box, pulled.pressed_box && pulled.on_box);
            if over {
                let state = if down { State::Pressed } else { State::Hover };
                cx.surface_as(Part::Tool, state, place);
            }
            let by = if down { line } else { 0 };
            cx.small_cross(place.translate(by, by), cx.color(Paint::Ink));
            spec = spec.within((place.x - cx.px(3.0) - at.x).max(0));
        }
        let words = cx.lay_out_as(&spec);
        cx.text(&words, at);
        if cx.mood().shows_focus {
            let size = words.size();
            let around =
                Rect::new(at.x, at.y, size.width, size.height).inset_by(-3 * line, 0, -3 * line, 0);
            cx.focus_ring(Part::Focus, around);
        }
    }

    fn has_focus_ring(&self) -> bool {
        false
    }

    fn actions(&self) -> &'static [&'static str] {
        if self.open.is_some() { &["close"] } else { &[] }
    }

    fn act(&self, action: &str, _: Option<&str>, cx: &mut InputCx) -> Result<(), Refusal> {
        if action != "close" || self.open.is_none() {
            return Err(Refusal::unsupported(action));
        }
        cx.tell_for(self.strip.clone(), What::Part(self.at));
        Ok(())
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        if let Some(taken) = self.pull(input, cx) {
            return taken;
        }
        if let Input::Key(press) = input
            && press.mods.is_none()
        {
            let (at, id) = match press.key {
                Key::Left => &self.before,
                Key::Right => &self.after,
                _ => return click(input, cx, |cx| self.choose(self.at, cx)),
            };
            cx.focus_on(id.clone());
            self.choose(*at, cx);
            return true;
        }
        // As with the tabs of windows, the press counts and not the release.
        if let Input::Press {
            button: crate::MouseButton::Left,
            ..
        } = input
        {
            self.choose(self.at, cx);
            return true;
        }
        matches!(input, Input::Release { .. })
    }

    fn focusable(&self) -> bool {
        true
    }
}
