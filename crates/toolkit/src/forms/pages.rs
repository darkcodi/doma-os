//! Several pages in one window: a list of them at the side, as in Settings, or tabs above.

use accesskit::Role as Kit;

use crate::{
    app::ViewCx,
    collections::List,
    control::{Control, Input, InputCx, click},
    controls::{icon, text},
    draw::DrawCx,
    event::{Key, Selection, Value, What},
    geometry::Rect,
    look::{Look, Paint, Part},
    style::{Align, Flow, Lay, Len},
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
    let list = &look.size.list;
    let margin = sizes.pages_margin;
    let mut view = List::new(id.as_str(), pages.len())
        .name(name)
        .selection(&Selection::one(chosen))
        .row_height(sizes.page_row)
        .show(cx, |at| {
            let page = &pages[at];
            let picture = page
                .icon
                .as_ref()
                .map(|name| icon(name.as_str(), look.size.icon_medium));
            row_of(picture, page)
                .gap(list.gap)
                .paddings(0.0, list.item_padding, 0.0, list.item_padding)
                .id(page.id.clone().unwrap_or_else(|| format!("{id}.{at}")))
                .name(page.text.as_str())
                .disabled(page.disabled)
        })
        .surface(Part::Sunk)
        .paddings(2.0, 0.0, 2.0, 0.0)
        .margins(margin, 0.0, margin, margin)
        .width(sizes.pages)
        .share(0.0)
        .rigid();
    // They all fit, so there is no scroll bar.
    if let Some(scroll) = &mut view.scroll {
        scroll.down = false;
    }
    view
}

fn row_of(picture: Option<View>, page: &Choice) -> View {
    crate::row(picture.into_iter().chain([text(page.text.as_str()).grow()]))
}

/// Pages behind tabs. Tells the app [`What::Change`] with [`Value::Choice`] and this ID.
///
/// ```
/// use doma_toolkit::{tabs, text};
/// tabs("about.tabs", 0, ["This computer", "Licenses"], text("The first page"));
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
        };
        View::of(ids[at].as_str(), Kit::Tab, tab)
            .name(page.text.as_str())
            .disabled(page.disabled)
            .selected(at == chosen)
            .child(text(page.text.as_str()).role(crate::Role::None))
    });
    let mut strip = crate::row(titles)
        .align(Align::Start)
        .id(id.as_str())
        .role(Kit::TabList);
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
        let side = Some(Len::Px(look.size.unit * 2.0));
        Lay {
            height: Some(Len::Px(look.size.control + look.size.window.border)),
            padding: [None, side, None, side],
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn draw(&self, cx: &mut DrawCx) {
        let rect = cx.rect();
        let line = cx.px(1.0);
        let (dark, light) = (cx.color(Paint::ShadeDeep), cx.color(Paint::Light));
        let edge = Rect::new(rect.x, rect.bottom() - 2 * line, rect.width, line);
        cx.fill(edge, dark);
        let below = edge.translate(0, line);
        cx.fill(below, light);
        cx.fill(Rect::new(below.x, below.y, line, line), dark);
        cx.fill(Rect::new(below.right() - line, below.y, line, line), dark);
    }
}

/// The page below the tabs: raised, as a paper on a pile.
#[derive(Debug, PartialEq)]
struct PageBox;

impl Control for PageBox {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let line = Some(Len::Px(look.size.window.border));
        Lay {
            padding: [None, line, line, line],
            min_height: Some(Len::Px(0.0)),
            ..Lay::default()
        }
    }

    fn draw(&self, cx: &mut DrawCx) {
        let rect = cx.rect();
        let line = cx.px(1.0);
        let (dark, light) = (cx.color(Paint::ShadeDeep), cx.color(Paint::Light));
        cx.fill(Rect::new(rect.x, rect.y, line, rect.height), dark);
        cx.fill(
            Rect::new(rect.right() - line, rect.y, line, rect.height),
            dark,
        );
        cx.fill(
            Rect::new(rect.x, rect.bottom() - line, rect.width, line),
            dark,
        );
        cx.fill(
            Rect::new(rect.x + line, rect.y, line, rect.height - line),
            light,
        );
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
        let side = Some(Len::Px(look.size.button.padding));
        // Those behind stand a little lower.
        let lower = if self.front { 0.0 } else { 2.0 };
        Lay {
            flow: Some(Flow::Row),
            align: Some(Align::Center),
            height: Some(Len::Px(look.size.control - lower)),
            padding: [None, side, None, side],
            // Neighbors share their line.
            margin: [Some(Len::Px(lower)), Some(Len::Px(-1.0)), None, None],
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn draw(&self, cx: &mut DrawCx) {
        let rect = cx.rect();
        let line = cx.px(1.0);
        let ground = if self.front {
            cx.color(Paint::Face)
        } else if cx.mood().hover {
            cx.color(Paint::FaceUp)
        } else {
            cx.color(Paint::FaceDown)
        };
        let dark = cx.color(Paint::ShadeDeep);
        cx.fill(rect, ground);
        cx.fill(Rect::new(rect.x, rect.y, rect.width, line), dark);
        cx.fill(Rect::new(rect.x, rect.y, line, rect.height), dark);
        cx.fill(
            Rect::new(rect.right() - line, rect.y, line, rect.height),
            dark,
        );
        let light = cx.color(Paint::Light);
        let inside = Rect::from_edges(
            rect.x + line,
            rect.y + line,
            rect.right() - line,
            rect.bottom(),
        );
        cx.fill(Rect::new(inside.x, inside.y, inside.width, line), light);
        cx.fill(Rect::new(inside.x, inside.y, line, inside.height), light);
        if self.front {
            // It opens into the page.
            let below = Rect::new(inside.x, rect.bottom(), inside.width, line);
            cx.fill(below, ground);
        } else {
            cx.fill(
                Rect::new(rect.x, rect.bottom() - line, rect.width, line),
                dark,
            );
        }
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
