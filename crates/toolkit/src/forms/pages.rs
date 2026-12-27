//! Several pages in one window: a list of them at the side, as in Settings, or tabs above.

use accesskit::Role as Kit;

use crate::{
    app::ViewCx,
    collections::{List, item_name},
    control::{Control, Input, InputCx, MeasureCx, Space, click},
    controls::icon,
    draw::DrawCx,
    event::{Key, Selection, Value, What},
    geometry::{Point, Rect, Size},
    look::{Look, Paint, Part, State, Type},
    review::Flaw,
    style::{Align, Lay, Len},
    text::TextSpec,
    view::View,
};

use super::Choice;

/// The list of pages at the left side of a window, as in Settings. Tells the app [`What::Select`] with the ID of the
/// list, as every list does.
///
/// ```
/// # use doma_toolkit::*;
/// # fn view(page: usize, cx: &ViewCx) -> View {
/// row([
///     pages("settings.pages", "Pages", page, [
///         Choice::new("Wi-Fi").id("settings.page.wifi").icon("wifi"),
///         Choice::new("Bluetooth").id("settings.page.bluetooth").icon("bluetooth"),
///     ], cx),
///     column([text("The page")]).grow(),
/// ]).align(Align::Stretch)
/// # }
/// ```
#[track_caller]
pub fn pages<C: Into<Choice>>(
    id: impl Into<String>,
    name: impl Into<String>,
    chosen: usize,
    pages: impl IntoIterator<Item = C>,
    cx: &ViewCx,
) -> View {
    let id = id.into();
    let pages: Vec<Choice> = pages.into_iter().map(Into::into).collect();
    let look = cx.look();
    let sizes = &look.size.settings;
    let mut view = List::new(id.as_str(), pages.len())
        .name(name)
        .selection(&Selection::one(chosen))
        .row_height(sizes.page_row)
        .only_chooses()
        .show(cx, |at| {
            let page = &pages[at];
            let picture = page
                .icon
                .as_ref()
                .map(|name| icon(name.as_str(), look.size.icon));
            crate::row(picture.into_iter().chain([item_name(page.text.as_str())]))
                .gap(5.0)
                .paddings(0.0, 0.0, 0.0, 6.0)
                .id(page.id.clone().unwrap_or_else(|| format!("{id}.{at}")))
                .name(page.text.as_str())
                .disabled(page.disabled)
        })
        .surface(Part::Sunk)
        .width(sizes.pages)
        .share(0.0)
        .rigid();
    // They all fit, so there is no scroll bar.
    if let Some(scroll) = &mut view.scroll {
        scroll.down = false;
    }
    view
}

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
}

impl PageTab {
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
        let side = px(sizes.tab_padding + more);
        Lay {
            height: px(if self.front {
                sizes.tab + sizes.tab_front + 1.0
            } else {
                sizes.tab
            }),
            padding: [None, side, None, side],
            margin: [px(sizes.tab_front - more), px(-more), None, px(-more)],
            shrink: Some(0.0),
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
        let words = cx.lay_out_as(&TextSpec::new(name, Type::Body));
        let at = Point::new(cx.inner().x, top + cx.px(2.0));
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

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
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
