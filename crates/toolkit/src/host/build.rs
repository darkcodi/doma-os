//! From the app's state to the list of things to draw.

use std::{cell::RefCell, collections::HashSet};

use doma_look::Fill;

use super::{Content, Host, Mark, Win, WinId};
use crate::{
    app::{Extent, Kind, Told, ViewCx},
    collections::Items,
    control::{MeasureCx, px},
    controls::{draw_bars, menu_view},
    draw::{DrawCx, Drawn, Mood, Op, difference, key_of, surface, tone},
    geometry::{Point, Rect, Region, Size},
    layout::{Element, LayoutCx, ScrollPos, flatten, lay_out},
    look::{Color, Paint, Part, State},
    style::Len,
};

impl Host {
    /// The size a window should open with, in logical pixels. For windows that follow their content, this lays it out.
    pub fn wanted_size(&mut self, id: WinId) -> (f32, f32) {
        let Some(at) = self.at(id) else {
            return (1.0, 1.0);
        };
        let extent = self.wins[at].spec.size;
        let win = &self.wins[at];
        if win.resized {
            return win.size;
        }
        match extent {
            Extent::Fixed(width, height) => return (width, height),
            Extent::Fit | Extent::FitHeight(_) => {}
        }
        if self.wins[at].mark == Mark::State {
            self.make_view(at);
        }
        let size = self.natural_size(at);
        self.wins[at].needs(Mark::Layout);
        size
    }

    /// How large the content wants to be.
    pub(super) fn natural_size(&mut self, at: usize) -> (f32, f32) {
        let scale = self.wins[at].scale;
        let width = match self.wins[at].spec.size {
            Extent::Fixed(..) => return self.wins[at].size,
            Extent::FitHeight(width) => Some(px(width, scale)),
            Extent::Fit => None,
        };
        let least = self.wins[at].spec.min_size;
        let size = self.arrange(at, width, None);
        // Windows are a whole number of logical pixels large.
        let logical = |px: i32| (px as f32 / scale - 0.01).ceil();
        // Whatever is in it, a window isn't larger than the display. What doesn't fit scrolls.
        let most = self.display_of(&self.wins[at]);
        (
            width
                .map_or(logical(size.width), logical)
                .max(least.0)
                .min(most.0),
            logical(size.height).max(least.1).min(most.1),
        )
    }

    /// Makes the picture's list again as far as needed, and notes what became different. True if there is something
    /// to paint.
    pub fn build(&mut self, id: WinId) -> bool {
        let Some(at) = self.at(id) else { return false };
        self.glide_on(at);
        self.go_on(at);
        let Some(at) = self.at(id) else { return false };
        if self.wins[at].mark == Mark::Nothing {
            return !self.wins[at].damage.is_empty();
        }
        let mut mark = std::mem::take(&mut self.wins[at].mark);
        let unlaid = std::mem::take(&mut self.wins[at].unlaid);
        if mark == Mark::State {
            if self.make_view(at) || unlaid {
                mark = Mark::Layout;
            } else {
                mark = Mark::Paint;
            }
        }
        if mark == Mark::Layout {
            self.follow_content(at);
            self.lay_out(at);
            // A list may show more now than the view knew.
            for _ in 0..2 {
                if self.view_knows_enough(at) {
                    break;
                }
                self.make_view(at);
                self.lay_out(at);
            }
            self.scroll_to_wishes(at);
        }
        self.wins[at].reveal_parts.clear();
        self.settle_focus(at);
        self.under_pointer(at);
        self.draw(at);
        // Giving somebody the keyboard may have scrolled there.
        self.wins[at].mark = if self.wins[at].unlaid {
            Mark::Layout
        } else {
            Mark::Nothing
        };
        !self.wins[at].damage.is_empty()
    }

    /// Asks the app for the view. False if it is the same as before.
    pub(super) fn make_view(&mut self, at: usize) -> bool {
        let win = &self.wins[at];
        let (view, told) = match win.content {
            Content::App => {
                let scrolled = win
                    .elements
                    .iter()
                    .filter_map(|element| {
                        let scrolled = element.scroll?;
                        let at = (scrolled.at, scrolled.port.size(), scrolled.room());
                        Some((element.view.id.clone(), at))
                    })
                    .collect();
                let cx = ViewCx {
                    look: &self.look,
                    scale: win.scale,
                    size: win.size,
                    active: win.active,
                    keyboard: self.keyboard.clone(),
                    display: self.display_of(win),
                    now: self.clock.time(),
                    scrolled,
                    told: RefCell::default(),
                    made: (win.id, self.counts.views),
                    trial: win.trial,
                    tools: RefCell::new((&mut self.texts, &mut self.art)),
                };
                let view = self.app.view(&win.spec.key, &cx);
                (view, cx.told.into_inner())
            }
            Content::Tip(ref words) => (super::tips::tip_view(words, &self.look), Vec::new()),
            Content::Menu => {
                let Some(menu) = self.menus.iter().find(|menu| menu.win == win.id) else {
                    return false;
                };
                (
                    menu_view(&menu.items, menu.hot, menu.list, &self.look),
                    Vec::new(),
                )
            }
        };
        self.counts.views += 1;
        let elements = flatten(view, &self.look);
        let win = &mut self.wins[at];
        win.told = told;
        let same = elements.len() == win.elements.len()
            && elements.iter().zip(&win.elements).all(|(new, old)| {
                new.key == old.key
                    && new.parent == old.parent
                    && new.view.same_without_children(&old.view)
            });
        if same {
            return false;
        }
        win.elements = elements;
        win.tree_changed = true;
        // Once for each window, also if it opens again on another desktop.
        let sound = win.elements.iter().find_map(|one| one.view.sound);
        if let Some(sound) = sound
            && matches!(win.spec.kind, Kind::Dialog { .. })
            && !win.trial
            && !std::mem::replace(&mut win.sounded, true)
        {
            self.requests.push(super::Request::Sound(sound));
        }
        let win = &mut self.wins[at];
        for element in &win.elements {
            if let Some(to) = element.view.scroll.and_then(|scroll| scroll.to_across) {
                win.memory.state::<ScrollPos>(element.key).x = f64::from(to) / f64::from(win.scale);
            }
            if let Some(to) = element.view.scroll.and_then(|scroll| scroll.to) {
                // Not kept for the next start: the app knows it.
                win.memory.state::<ScrollPos>(element.key).y = f64::from(to) / f64::from(win.scale);
            }
        }
        true
    }

    /// Resizes a window that is as large as its content.
    fn follow_content(&mut self, at: usize) {
        let win = &self.wins[at];
        if win.resized
            || win.spec.resizable && win.opened
            || matches!(win.spec.size, Extent::Fixed(..))
        {
            return;
        }
        let size = self.natural_size(at);
        let win = &mut self.wins[at];
        if (win.size.0 - size.0).abs() > 0.01 || (win.size.1 - size.1).abs() > 0.01 {
            win.size = size;
            win.damage = Region::of(Rect::from_size(win.canvas_size()));
            let id = win.id;
            if win.opened {
                self.requests.push(super::Request::Resize(id));
            }
        }
    }

    pub(super) fn lay_out(&mut self, at: usize) {
        let size = self.wins[at].content_size();
        self.arrange(at, Some(size.width), Some(size.height));
        self.counts.layouts += 1;
        let win = &mut self.wins[at];
        win.unlaid = false;
        win.tree_changed = true;
        // The room for its shadow is around a menu or a part of the desktop.
        let around = shadow_room(win, &self.look);
        if around != win.around {
            let before = win.corner();
            win.around = around;
            let after = win.corner();
            // The pointer may have come in before its first picture. It stays over the same place of the content.
            if let Some(at) = &mut win.pointer {
                *at = at.offset(after.x - before.x, after.y - before.y);
            }
            win.damage = Region::of(Rect::from_size(win.canvas_size()));
        }
        let Point { x: dx, y: dy } = win.corner();
        if (dx, dy) != (0, 0) {
            for element in &mut win.elements {
                element.rect = element.rect.translate(dx, dy);
                element.inner = element.inner.translate(dx, dy);
                element.clip = element.clip.translate(dx, dy);
                if let Some(scrolled) = &mut element.scroll {
                    scrolled.port = scrolled.port.translate(dx, dy);
                    for bar in [&mut scrolled.bar, &mut scrolled.across] {
                        *bar = bar.map(|bar| bar.translate(dx, dy));
                    }
                }
            }
        }
        let alive: HashSet<u64> = win.elements.iter().map(|element| element.key).collect();
        win.memory.retain(&alive);
    }

    pub(super) fn arrange(&mut self, at: usize, width: Option<i32>, height: Option<i32>) -> Size {
        let win = &mut self.wins[at];
        let texts = self.texts.laid_out;
        let size = lay_out(
            &mut win.elements,
            width,
            height,
            &mut LayoutCx {
                look: &self.look,
                texts: &mut self.texts,
                art: &mut self.art,
                memory: &mut win.memory,
                scale: win.scale,
            },
        );
        self.counts.texts += self.texts.laid_out - texts;
        size
    }

    /// Whether the rows the view made are enough for what shows.
    pub(super) fn view_knows_enough(&self, at: usize) -> bool {
        let win = &self.wins[at];
        let scrolled = |id: &str| {
            let element = win.elements.iter().find(|element| element.view.id == id)?;
            element.scroll
        };
        win.told.iter().all(|told| match told {
            Told::Part { id, part, across } => scrolled(id).is_none_or(|scrolled| {
                let (at, port, content) = (scrolled.at, scrolled.port, scrolled.content);
                let (from, to) = match across {
                    true => (at.x, (at.x + port.width).min(content.width)),
                    false => (at.y, (at.y + port.height).min(content.height)),
                };
                part.start <= from && to <= part.end
            }),
            Told::Room { id, room } => scrolled(id).is_none_or(|scrolled| scrolled.room() == *room),
            Told::Width { id, width } => {
                scrolled(id).is_none_or(|scrolled| scrolled.port.width == *width)
            }
            _ => true,
        })
    }

    fn scroll_to_wishes(&mut self, at: usize) {
        let id = self.wins[at].id;
        let menu = self.menus.iter_mut().find(|menu| menu.win == id);
        if let Some(line) = menu.and_then(|menu| menu.reveal.take()) {
            // The menu itself is the first element.
            self.reveal_whole(at, line + 1);
            if self.wins[at].mark == Mark::Layout {
                self.lay_out(at);
            }
        }
        for (key, part) in std::mem::take(&mut self.wins[at].reveal_parts) {
            if let Some(element) = self.wins[at].element(key) {
                self.reveal_part(at, element, part);
                if self.wins[at].mark == Mark::Layout {
                    self.lay_out(at);
                }
            }
        }
        for (view, place) in std::mem::take(&mut self.wins[at].scroll_wishes) {
            let elements = &self.wins[at].elements;
            let Some(element) = elements.iter().position(|own| own.view.id == view) else {
                continue;
            };
            if self.scroll_to(at, element, place.x, place.y) {
                self.lay_out(at);
                if !self.view_knows_enough(at) {
                    self.make_view(at);
                    self.lay_out(at);
                }
            }
        }
        for (list, row) in std::mem::take(&mut self.wins[at].reveal) {
            let win = &self.wins[at];
            let Some(element) = win
                .elements
                .iter()
                .position(|element| element.view.id == list)
            else {
                continue;
            };
            let control = win.elements[element].view.control.clone();
            let place = control.and_then(|control| {
                let (element, scale) = (&win.elements[element], win.scale);
                let mut cx = MeasureCx {
                    look: &self.look,
                    texts: &mut self.texts,
                    art: &mut self.art,
                    scale,
                    text_style: element.text_style,
                };
                let (top, height) = control.place_of(row, &mut cx)?;
                let (left, width) = control.place_across(row).unwrap_or((0, 1));
                Some(Rect::new(left, top, width, height))
            });
            if let Some(place) = place
                && self.scroll_until(at, element, place)
            {
                self.lay_out(at);
                if !self.view_knows_enough(at) {
                    self.make_view(at);
                    self.lay_out(at);
                }
            }
        }
    }

    /// Scrolls until this part of the content shows. False if it already did.
    pub(super) fn scroll_until(&mut self, at: usize, element: usize, part: Rect) -> bool {
        let Some(scrolled) = self.wins[at].elements[element].scroll else {
            return false;
        };
        let along = |from: i32, room: i32, start: i32, length: i32| {
            if start < from || length > room {
                start
            } else if start + length > from + room {
                start + length - room
            } else {
                from
            }
        };
        let port = scrolled.port;
        let x = along(scrolled.at.x, port.width, part.x, part.width);
        let y = along(scrolled.at.y, port.height, part.y, part.height);
        self.scroll_to(at, element, x, y)
    }

    /// Scrolls to this place, as far as it goes. False if it was there already. It is remembered in any case: what was further
    /// away while there was more would come back with the next content that is as large.
    pub(super) fn scroll_to(&mut self, at: usize, element: usize, x: i32, y: i32) -> bool {
        let win = &mut self.wins[at];
        let Some(scrolled) = win.elements[element].scroll else {
            return false;
        };
        let most = scrolled.most();
        let (x, y) = (x.clamp(0, most.x), y.clamp(0, most.y));
        let scale = f64::from(win.scale);
        let (key, id) = (
            win.elements[element].key,
            win.elements[element].view.id.clone(),
        );
        *win.memory.kept::<ScrollPos>(key, &id) = ScrollPos {
            x: f64::from(x) / scale,
            y: f64::from(y) / scale,
        };
        if (x, y) == (scrolled.at.x, scrolled.at.y) {
            return false;
        }
        win.glide = None;
        win.needs(Mark::Layout);
        self.worth_saving();
        true
    }

    /// Makes the list of things to draw, and compares it with the last one.
    pub(super) fn draw(&mut self, at: usize) {
        let win = &mut self.wins[at];
        let open_menus: Vec<(u64, WinId)> = self
            .menus
            .iter()
            .map(|menu| (menu.owner_key, menu.owner))
            .collect();
        let look = self.look.clone();
        let scale = win.scale;
        let whole = Rect::from_size(win.canvas_size());
        let content = win.content_rect();
        let mut list: Vec<Drawn> = Vec::with_capacity(win.elements.len() + 1);
        if !win.is_see_through() {
            list.push(Drawn {
                key: 0,
                clip: whole,
                ops: vec![Op::Fill {
                    rect: whole,
                    color: look.color(Paint::Face),
                }],
            });
        }
        let texts = self.texts.laid_out;
        let mut inks: Vec<Color> = Vec::with_capacity(win.elements.len());
        // Whether a selection is navy there. In a list without the keyboard it is as grey as in an idle window.
        let mut lit: Vec<bool> = Vec::with_capacity(win.elements.len());
        // Up to this element, the item with this number would take what is dragged. It looks selected.
        let mut dropping: Option<(usize, usize)> = None;
        let mut taker = 0..0;
        // Elements whose end hasn't come yet. What is above their children is drawn there.
        let mut open: Vec<usize> = Vec::new();
        // Those that move by themselves.
        let mut again: Vec<u64> = Vec::new();
        let Win {
            elements,
            memory,
            hover,
            held,
            focus,
            ring,
            active,
            maximized,
            pointer,
            id,
            ..
        } = win;
        let pointer = *pointer;
        let keyboard = focus.and_then(|key| elements.iter().position(|own| own.key == key));
        for index in 0..=elements.len() {
            while let Some(last) = open.last().copied() {
                if index < elements[last].end {
                    break;
                }
                open.pop();
                let element = &elements[last];
                let mut cx = cx_for(
                    element,
                    &look,
                    inks[last],
                    scale,
                    &mut self.texts,
                    &mut self.art,
                    memory,
                    mood_of(
                        element,
                        hover,
                        held,
                        *focus,
                        *ring,
                        lit[last],
                        *maximized,
                        pointer,
                        &open_menus,
                        *id,
                    ),
                );
                if let Some(scrolled) = &element.scroll
                    && scrolled.bars().next().is_some()
                {
                    let held = held.filter(|held| held.key == element.key);
                    draw_bars(scrolled, held.map(|held| held.by), pointer, &mut cx);
                    // On its own, because a control may cut off what it draws next.
                    list.push(Drawn {
                        key: key_of((element.key, "bar")),
                        clip: cx.clip,
                        ops: std::mem::take(&mut cx.ops),
                    });
                }
                if let Some(control) = &element.view.control {
                    control.draw_over(&mut cx);
                }
                if cx.again {
                    again.push(element.key);
                }
                if !cx.ops.is_empty() {
                    list.push(Drawn {
                        key: key_of((element.key, "over")),
                        clip: cx.clip,
                        ops: cx.ops,
                    });
                }
            }
            let Some(element) = elements.get(index) else {
                break;
            };
            let items = element
                .view
                .control
                .as_ref()
                .and_then(|control| control.as_any().downcast_ref::<Items>());
            let has_keyboard = keyboard.is_none_or(|at| (index..element.end).contains(&at));
            let above = element.parent.map_or(*active, |parent| lit[parent]);
            lit.push(above && (items.is_none() || has_keyboard));
            if items.is_some() {
                let item = Items::dropping(memory, element.key);
                dropping = item.map(|item| (element.end, item));
            }
            if let Some(item) = element.view.item
                && dropping == Some((dropping.map_or(0, |(end, _)| end), item))
            {
                taker = index..element.end;
            }
            let mut mood = mood_of(
                element,
                hover,
                held,
                *focus,
                *ring,
                lit[index],
                *maximized,
                pointer,
                &open_menus,
                *id,
            );
            let is_row = element.view.item.is_some() && !element.view.by_name;
            if taker.contains(&index) && (is_row || element.view.is_name()) {
                (mood.selected, mood.active) = (true, true);
            }
            let above = element
                .parent
                .map_or(look.color(Paint::Ink), |parent| inks[parent]);
            let ink = ink_of(element, mood, above, &look);
            inks.push(ink);
            open.push(index);
            // Rows beyond the edge cost nothing.
            if element.clip.is_empty() || !element.clip.intersects(element.rect.inset(-8)) {
                continue;
            }
            let mut cx = cx_for(
                element,
                &look,
                ink,
                scale,
                &mut self.texts,
                &mut self.art,
                memory,
                mood,
            );
            if let Some(part) = element.surface {
                // A box that is only a drawing follows the row it is in.
                let state = if element.on_selection && element.view.control.is_none() {
                    if mood.active {
                        State::Selected
                    } else {
                        State::Idle
                    }
                } else {
                    mood.state()
                };
                surface(look.surface(part, state), element.rect, scale, &mut cx.ops);
                // Among several that are selected, the dotted line says where the keyboard is.
                let is_selected = state == State::Selected;
                let dotted = match element.view.lead {
                    Some(lead) => lead && mood.active && (is_selected || keyboard.is_some()),
                    None => is_selected && element.view.is_name(),
                };
                if let Some(dots) = look.surface(part, State::Focus).dots.filter(|_| dotted) {
                    let ink = look.color(Paint::Ink);
                    let color = if is_selected { dots.color } else { ink };
                    cx.dots(doma_look::Dots { color, ..dots }, element.rect);
                }
            }
            if let Some(control) = &element.view.control {
                control.draw(&mut cx);
                if mood.shows_focus && control.has_focus_ring() {
                    let part = element
                        .surface
                        .filter(|part| {
                            let (focus, rest) = (
                                look.surface(*part, State::Focus),
                                look.surface(*part, State::Rest),
                            );
                            (&focus.ring, focus.dots) != (&rest.ring, rest.dots)
                        })
                        .unwrap_or(Part::Focus);
                    cx.focus_ring(part, element.rect);
                }
            }
            if cx.again {
                again.push(element.key);
            }
            if !cx.ops.is_empty() {
                list.push(Drawn {
                    key: element.key,
                    clip: cx.clip,
                    ops: cx.ops,
                });
            }
        }
        // The shadow of a menu or a part of the desktop reaches out of its content, everything else stays in.
        if content != whole {
            let root = elements.first().map(|root| root.key);
            for drawn in &mut list {
                drawn.clip = if Some(drawn.key) == root {
                    whole
                } else {
                    drawn.clip.intersect(content)
                };
            }
        }
        self.counts.texts += self.texts.laid_out - texts;
        let win = &mut self.wins[at];
        let changed = difference(&win.drawn, &list).clipped(whole);
        win.damage.add_all(&changed);
        win.drawn = list;
        if !win.trial {
            self.goes_on(at, again);
        }
    }

    /// Everything has to be painted again, for example because the pictures are gone.
    pub fn damage_all(&mut self, id: WinId) {
        if let Some(at) = self.at(id) {
            let win = &mut self.wins[at];
            win.damage = Region::of(Rect::from_size(win.canvas_size()));
        }
    }

    /// Forgets texts and pictures that weren't needed lately. Call it after painting.
    /// How many texts and letters are kept, so that they are only made once.
    pub fn kept(&self) -> (usize, usize) {
        (self.texts.kept(), self.painter.kept())
    }

    pub fn tidy(&mut self) {
        self.texts.next_round();
        self.art.next_round();
    }
}

#[allow(clippy::too_many_arguments)]
fn mood_of(
    element: &Element,
    hover: &[u64],
    held: &Option<super::Held>,
    focus: Option<u64>,
    ring: bool,
    active: bool,
    maximized: bool,
    pointer: Option<Point>,
    open_menus: &[(u64, WinId)],
    win: WinId,
) -> Mood {
    let key = element.key;
    let interactive = element
        .view
        .control
        .as_ref()
        .is_some_and(|control| control.interactive());
    let holds = held.is_some_and(|held| held.key == key);
    let over = pointer.is_some_and(|at| element.rect.intersect(element.clip).contains(at));
    let focused = active && focus == Some(key);
    Mood {
        hover: interactive && hover.contains(&key) && held.is_none_or(|held| held.key == key),
        pressed: interactive && holds && over,
        selected: element.view.selected || open_menus.contains(&(key, win)),
        disabled: element.disabled,
        focused,
        shows_focus: focused
            && (ring
                || element
                    .view
                    .control
                    .as_ref()
                    .is_some_and(|control| control.always_shows_focus())),
        active,
        maximized,
        // In a window without the keyboard, the selection is grey, and words on it stay black.
        on_selection: element.on_selection && active,
    }
}

/// The color of text: from the control itself, the box it is in, or whatever it is inside of.
fn ink_of(element: &Element, mood: Mood, above: Color, look: &crate::look::Look) -> Color {
    if let Some(paint) = element.view.ink {
        return tone(look, paint, mood);
    }
    if let Some(part) = element.surface {
        let own = look.surface(part, mood.state());
        if own.ink != look.color(Paint::Ink) {
            return own.ink;
        }
        if own.fill != Fill::None {
            return own.ink;
        }
    }
    if element.disabled && above == look.color(Paint::Ink) {
        return look.color(Paint::InkOff);
    }
    above
}

#[allow(clippy::too_many_arguments)]
fn cx_for<'a>(
    element: &'a Element,
    look: &'a crate::look::Look,
    ink: Color,
    scale: f32,
    texts: &'a mut crate::text::TextEngine,
    art: &'a mut crate::art::Art,
    memory: &'a mut crate::memory::Memory,
    mood: Mood,
) -> DrawCx<'a> {
    DrawCx {
        look,
        texts,
        art,
        memory,
        scale,
        key: element.key,
        view: &element.view,
        rect: element.rect,
        inner: element.inner,
        clip: element.clip,
        scrolled: element.scroll,
        mood,
        ink,
        text_style: element.text_style,
        ops: Vec::new(),
        again: false,
    }
}

/// How far the shadow of the outermost box reaches: top, right, bottom, left. The compositor draws the shadows of
/// windows, but it knows nothing of the shape of a menu.
fn shadow_room(win: &Win, look: &crate::look::Look) -> [i32; 4] {
    if !win.is_see_through() {
        return [0; 4];
    }
    let Some(part) = win.elements.first().and_then(|root| root.surface) else {
        return [0; 4];
    };
    let mut room = [0.0f32; 4];
    for shadow in &look.surface(part, State::Rest).shadow {
        room[0] = room[0].max(shadow.blur - shadow.y);
        room[1] = room[1].max(shadow.blur + shadow.x);
        room[2] = room[2].max(shadow.blur + shadow.y);
        room[3] = room[3].max(shadow.blur - shadow.x);
    }
    let mut room = room.map(|px| px.ceil() as i32);
    // At the edge of the display there is no room for a shadow, and nobody would see it.
    if let Kind::Bar(bar) = &win.spec.kind {
        for (side, room) in room.iter_mut().enumerate() {
            let at_edge = matches!(bar.margins[side], Len::Auto | Len::Px(0.0) | Len::Part(0.0));
            if bar.sides[side] && at_edge {
                *room = 0;
            }
        }
    }
    room
}
