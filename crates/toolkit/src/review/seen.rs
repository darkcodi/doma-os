//! What there is to see in a window, and whose it is.

use std::collections::HashMap;

use accesskit::Role as Kit;

use super::Sight;
use crate::{
    draw::{Drawn, Op, key_of},
    geometry::Rect,
    host::Win,
    layout::{Element, children},
    paint::Painter,
    style::Flow,
    text::TextLayout,
    view::Role,
};

/// One text, as it is drawn.
pub(crate) struct Words {
    pub element: usize,
    pub text: TextLayout,
    /// The pixels that the letters of each line touch.
    pub lines: Vec<Rect>,
    /// All of them.
    pub ink: Rect,
    /// Nothing of it shows outside of this.
    pub clip: Rect,
    /// Where its first line stands.
    pub base: i32,
}

/// Something that people see as one thing.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// The words with this number.
    Words(usize),
    /// A box with lines around it or a ground of its own.
    Box,
    Picture,
}

#[derive(Clone, Copy)]
pub(crate) struct Thing {
    pub element: usize,
    pub kind: Kind,
    /// The part of it that shows.
    pub rect: Rect,
}

pub(crate) struct Seen<'a> {
    pub elements: &'a [Element],
    pub window: Rect,
    pub scale: f32,
    pub sight: Sight,
    pub words: Vec<Words>,
    /// The words that each element draws.
    pub words_of: Vec<Vec<usize>>,
    /// Everything that shows, in the order of the elements.
    pub things: Vec<Thing>,
    /// The box that an element draws around itself, all of it.
    pub boxes: Vec<Option<Rect>>,
}

/// Where words can be that nobody sees.
const FAR: i32 = 1 << 24;

impl<'a> Seen<'a> {
    pub fn of(win: &'a Win, painter: &mut Painter) -> Seen<'a> {
        let count = win.elements.len();
        let mut seen = Seen {
            elements: &win.elements,
            window: win.content_rect(),
            scale: win.scale,
            sight: Sight {
                scale: win.scale,
                size: win.size,
            },
            words: Vec::new(),
            words_of: vec![Vec::new(); count],
            things: Vec::new(),
            boxes: vec![None; count],
        };
        let mut owners = HashMap::with_capacity(2 * count);
        for (at, element) in win.elements.iter().enumerate() {
            owners.insert(element.key, at);
            owners.insert(key_of((element.key, "over")), at);
        }
        for drawn in &win.drawn {
            if let Some(element) = owners.get(&drawn.key) {
                seen.add(*element, drawn, painter);
            }
        }
        seen.things.sort_by_key(|thing| thing.element);
        seen
    }

    fn add(&mut self, element: usize, drawn: &Drawn, painter: &mut Painter) {
        let mut around = Rect::EMPTY;
        for (at, op) in drawn.ops.iter().enumerate() {
            match op {
                Op::Text { text, at: from, .. } => {
                    // Words that can't be used have a light copy below them.
                    let next = drawn.ops.get(at + 1);
                    if let Some(Op::Text {
                        text: next, at: to, ..
                    }) = next
                        && next == text
                        && from.x - to.x == from.y - to.y
                        && (from.x - to.x).abs() <= 4
                    {
                        continue;
                    }
                    let lines: Vec<Rect> = painter
                        .touched(text)
                        .into_iter()
                        .filter(|line| !line.is_empty())
                        .map(|line| line.translate(from.x, from.y))
                        .collect();
                    let ink = lines.iter().fold(Rect::EMPTY, |all, line| all.union(*line));
                    if ink.is_empty() {
                        continue;
                    }
                    let index = self.words.len();
                    self.words_of[element].push(index);
                    self.words.push(Words {
                        element,
                        text: text.clone(),
                        lines,
                        ink,
                        clip: drawn.clip,
                        base: from.y + text.baseline(),
                    });
                    self.show(element, Kind::Words(index), ink.intersect(drawn.clip));
                }
                Op::Picture { rect, .. } => {
                    self.show(element, Kind::Picture, rect.intersect(drawn.clip));
                }
                Op::Fill { rect, .. }
                | Op::Shade { rect, .. }
                | Op::Tile { rect, .. }
                | Op::Outline { rect, .. } => around = around.union(*rect),
                Op::Cells { .. } | Op::Trail { .. } => around = around.union(op.bounds()),
                Op::Shadow { .. } | Op::Path { .. } | Op::Upwards { .. } => {}
            }
        }
        // Not a line between two parts, and not the sign on a button.
        let own = self.elements[element].rect;
        let least = (6.0 * self.scale) as i32;
        let around = around.intersect(own);
        if around.width >= least.max(own.width - 2) && around.height >= least.max(own.height - 2) {
            self.boxes[element] = Some(around);
            self.show(element, Kind::Box, around.intersect(drawn.clip));
        }
    }

    fn show(&mut self, element: usize, kind: Kind, rect: Rect) {
        if !rect.is_empty() {
            self.things.push(Thing {
                element,
                kind,
                rect,
            });
        }
    }

    /// What there is to see in this element and in everything inside of it.
    pub fn things_in(&self, at: usize) -> &[Thing] {
        let place = |element: usize| self.things.partition_point(|thing| thing.element < element);
        &self.things[place(at)..place(self.elements[at].end)]
    }

    pub fn role(&self, at: usize) -> Option<Kit> {
        match self.elements[at].view.role {
            Role::Is(role) => Some(role),
            _ => None,
        }
    }

    pub fn flow(&self, at: usize) -> Flow {
        self.elements[at].lay.flow.unwrap_or_default()
    }

    /// Whether it does something when somebody clicks on it.
    pub fn is_used(&self, at: usize) -> bool {
        let view = &self.elements[at].view;
        view.role != Role::None
            && view
                .control
                .as_ref()
                .is_some_and(|control| control.interactive())
    }

    /// Whether somebody writes in it. It shows as much of that as there is room for.
    pub fn is_written_in(&self, at: usize) -> bool {
        matches!(
            self.role(at),
            Some(
                Kit::TextInput
                    | Kit::MultilineTextInput
                    | Kit::PasswordInput
                    | Kit::SearchInput
                    | Kit::NumberInput
                    | Kit::SpinButton
                    | Kit::EditableComboBox
                    | Kit::UrlInput
            )
        )
    }

    /// The element and everything around it, from the inside to the window.
    pub fn around(&self, at: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(Some(at), |at| self.elements[*at].parent)
    }

    /// The elements directly inside of this one that the layout has put next to each other. What has a place of its own is
    /// meant to lie above the others, such as a balloon.
    pub fn laid_out_in(&self, at: usize) -> impl Iterator<Item = usize> + '_ {
        children(self.elements, at).filter(|child| self.elements[*child].lay.place.is_none())
    }

    /// The box in which the words of this element should stay.
    pub fn box_around(&self, at: usize) -> Option<Rect> {
        for around in self.around(at) {
            let own = &self.elements[around];
            // The title of a group stands on its upper line.
            let is_title = around == at && self.role(at) == Some(Kit::Group);
            if own.view.scroll.is_some() || is_title {
                return None;
            }
            if let Some(found) = self.boxes[around] {
                return Some(found);
            }
            if own.lay.place.is_some() {
                return None;
            }
        }
        None
    }

    /// The part of the window in which something of this element can show, after everything around it is scrolled there.
    /// `inside` is for what the element itself draws, which it may scroll too.
    pub fn reach(&self, at: usize, inside: bool) -> Rect {
        let (mut from, mut to) = ((-FAR, -FAR), (FAR, FAR));
        let mut limit = |rect: Rect, across: bool, down: bool| {
            if across {
                (from.0, to.0) = (from.0.max(rect.x), to.0.min(rect.right()));
            }
            if down {
                (from.1, to.1) = (from.1.max(rect.y), to.1.min(rect.bottom()));
            }
        };
        // Whether a box still limits it in this direction. Beyond something that scrolls, a box only limits that.
        let (mut across, mut down) = (true, true);
        let mut child = None;
        for around in self.around(at) {
            let own = &self.elements[around];
            if around == at && !inside {
                child = Some(at);
                continue;
            }
            if let (Some(scroll), Some(scrolled)) = (own.view.scroll, &own.scroll) {
                let (port, at) = (scrolled.port, scrolled.at);
                let content = Rect::new(
                    port.x - at.x,
                    port.y - at.y,
                    scrolled.content.width.max(port.width),
                    scrolled.content.height.max(port.height),
                );
                let sticks = child.is_some_and(|child| self.elements[child].view.sticky);
                // What sticks to the top reaches over the bar beside the rest.
                let more = scrolled.bar.map_or(0, |bar| bar.width);
                let wider = |rect: Rect| Rect::new(rect.x, rect.y, rect.width + more, rect.height);
                let place = if scroll.across { content } else { port };
                limit(if sticks { wider(place) } else { place }, across, false);
                let above = Rect::from_edges(port.x, own.rect.y, port.right(), port.y);
                let place = match (sticks, scroll.down) {
                    (true, _) => above,
                    (false, true) => content,
                    (false, false) => port,
                };
                limit(place, false, down);
                across &= !scroll.across;
                down &= !scroll.down || sticks;
            } else if own.lay.clip {
                limit(own.rect, across, down);
            }
            child = Some(around);
        }
        limit(self.window, across, down);
        Rect::from_edges(from.0, from.1, to.0, to.1)
    }

    /// What to call an element that may have no ID.
    pub fn name(&self, at: usize) -> String {
        let view = &self.elements[at].view;
        let words = self.words_of[at]
            .first()
            .map(|words| self.words[*words].text.said());
        if !view.id.is_empty() {
            view.id.clone()
        } else if let Some(words) =
            words.or(Some(view.name.as_str()).filter(|name| !name.is_empty()))
        {
            format!("“{words}”")
        } else {
            let above = self.elements[at].parent.map(|parent| self.around(parent));
            let named =
                above.and_then(|mut above| above.find(|at| !self.elements[*at].view.id.is_empty()));
            named.map_or("something".into(), |at| {
                format!("something in {}", self.elements[at].view.id)
            })
        }
    }
}
