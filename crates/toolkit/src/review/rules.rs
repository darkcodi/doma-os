//! The rules, one function for each. All of them look only at what shows, and none has an opinion on beauty.

use accesskit::Role as Kit;

use super::{
    Finding, Flaw,
    seen::{Kind, Seen, Thing, Words},
};
use crate::{
    geometry::Rect,
    host::Win,
    layout::{children, rounded},
    style::Flow,
};

/// As far apart as that, in logical pixels, two things still look as if they were meant to be on one line.
const NEAR: f32 = 3.0;
/// Two words closer than that, in logical pixels, look like one. A space is wider.
const GAP: f32 = 2.0;
/// Of a word that is shortened, at least so many letters have to stay.
const LETTERS: usize = 4;
/// So far, in logical pixels, a word may stand out of its place, such as a name below an icon.
const AIR: f32 = 4.0;
/// Half a line of text, in logical pixels. Nobody scrolls for less.
const LITTLE: f32 = 8.0;

pub(super) fn all(seen: &Seen, plain: &Win) -> Vec<Finding> {
    let mut found = Found {
        seen,
        near: (NEAR * seen.scale).round() as i32,
        list: Vec::new(),
    };
    found.cut();
    found.shortened();
    found.covered();
    found.crowded();
    found.outside();
    found.crooked();
    found.ragged();
    found.scrolls(plain);
    found.list
}

struct Found<'a> {
    seen: &'a Seen<'a>,
    near: i32,
    list: Vec<Finding>,
}

/// The side at which a box reaches furthest out of its limit, and how far. Less than 1 if it doesn't.
fn beyond(rect: Rect, limit: Rect) -> (i32, &'static str) {
    [
        (rect.right() - limit.right(), "at the right"),
        (rect.bottom() - limit.bottom(), "at the bottom"),
        (limit.x - rect.x, "at the left"),
        (limit.y - rect.y, "at the top"),
    ]
    .into_iter()
    .max_by_key(|(by, _)| *by)
    .unwrap_or_default()
}

impl Found<'_> {
    /// Whether it or something around it says that this is on purpose.
    fn is_meant(&self, flaw: Flaw, at: usize) -> bool {
        let mut around = self.seen.around(at);
        around.any(|at| self.seen.elements[at].view.on_purpose & flaw.bit() != 0)
    }

    fn note(&mut self, flaw: Flaw, at: usize, words: &str, place: Rect, what: String) {
        if self.is_meant(flaw, at) {
            return;
        }
        let elements = self.seen.elements;
        let named = self
            .seen
            .around(at)
            .find(|at| !elements[*at].view.id.is_empty());
        let finding = Finding {
            flaw,
            at: vec![self.seen.sight],
            id: named.map_or_else(String::new, |at| elements[at].view.id.clone()),
            words: words.to_string(),
            what,
            place,
            source: elements[at].view.source,
        };
        // One line of the source can make a hundred rows, and one of them says enough.
        let again = self.list.iter().any(|other| {
            other.flaw == flaw && other.source == finding.source && other.source.is_some()
        });
        if !again {
            self.list.push(finding);
        }
    }

    fn cut(&mut self) {
        let seen = self.seen;
        for words in &seen.words {
            let at = words.element;
            if seen.is_written_in(at) {
                continue;
            }
            let own = &seen.elements[at];
            let mut limit = seen.reach(at, true);
            // Some controls cut off by themselves what they draw.
            if own.scroll.is_none() && words.clip != own.clip.intersect(seen.window) {
                limit = limit.intersect(words.clip);
            }
            let (by, side) = beyond(words.ink, limit);
            // The edge of a smooth letter is allowed to be.
            if by > 1 {
                let what = match words.ink.intersect(limit).is_empty() {
                    true => "can't be seen, and no scrolling leads there".to_string(),
                    false => format!("is cut off {side}, {by} px of it"),
                };
                self.note(Flaw::Cut, at, words.text.said(), words.ink, what);
            }
        }
    }

    fn shortened(&mut self) {
        let seen = self.seen;
        for words in seen.words.iter().filter(|words| words.text.is_cut()) {
            let at = words.element;
            let kept = words.text.letters();
            let role = seen.role(at);
            let named = matches!(
                role,
                Some(
                    Kit::Button
                        | Kit::Link
                        | Kit::Tab
                        | Kit::CheckBox
                        | Kit::RadioButton
                        | Kit::MenuItem
                        | Kit::MenuItemCheckBox
                        | Kit::MenuItemRadio
                        | Kit::ColumnHeader
                        | Kit::Switch
                )
            );
            let told = seen
                .around(at)
                .any(|at| seen.elements[at].view.tooltip.is_some());
            if named && !told {
                let what = "is shortened, so nobody can read what it does".to_string();
                self.note(Flaw::Shortened, at, words.text.said(), words.ink, what);
            } else if kept < LETTERS && !seen.is_written_in(at) {
                let what = match kept {
                    0 => "is shortened to nothing".to_string(),
                    1 => "is shortened to one letter".to_string(),
                    _ => format!("is shortened to {kept} letters"),
                };
                self.note(Flaw::Shortened, at, words.text.said(), words.ink, what);
            }
        }
    }

    /// Neighbors in a row, a column or a grid have places of their own. They only meet if one of them is larger than its place.
    fn covered(&mut self) {
        let seen = self.seen;
        for at in 0..seen.elements.len() {
            // The words of a box, such as its title, and what is in it.
            for words in &seen.words_of[at] {
                let own = &seen.words[*words];
                let shown = own.ink.intersect(own.clip);
                let inside = seen.things_in(at).iter().find(|thing| {
                    thing.element != at
                        && self.is_laid_out(thing.element, at)
                        && meet(thing.rect, shown)
                });
                if let Some(other) = inside {
                    self.lie_on_each_other(
                        Thing {
                            element: at,
                            kind: Kind::Words(*words),
                            rect: shown,
                        },
                        *other,
                    );
                }
            }
            self.items_covered(at);
            if seen.flow(at) == Flow::Stack {
                continue;
            }
            let parts: Vec<(usize, Rect)> = seen
                .laid_out_in(at)
                .map(|child| {
                    let things = seen.things_in(child).iter();
                    (
                        child,
                        things.fold(Rect::EMPTY, |all, thing| all.union(thing.rect)),
                    )
                })
                .filter(|(_, all)| !all.is_empty())
                .collect();
            for (index, (one, all)) in parts.iter().enumerate() {
                for (other, others) in &parts[index + 1..] {
                    if !meet(*all, *others) {
                        continue;
                    }
                    let mut worst: Option<(i64, Thing, Thing)> = None;
                    for a in seen.things_in(*one) {
                        if !meet(a.rect, *others) || !self.is_laid_out(a.element, *one) {
                            continue;
                        }
                        for b in seen.things_in(*other) {
                            let area = a.rect.intersect(b.rect).area();
                            if meet(a.rect, b.rect)
                                && self.is_laid_out(b.element, *other)
                                && worst.is_none_or(|(most, ..)| {
                                    let words =
                                        |thing: &Thing| matches!(thing.kind, Kind::Words(_));
                                    area > most || words(a) && words(b)
                                })
                            {
                                worst = Some((area, *a, *b));
                            }
                        }
                    }
                    if let Some((_, a, b)) = worst {
                        self.lie_on_each_other(a, b);
                    }
                }
            }
        }
    }

    /// The items of an icon view have places of their own, which a person can choose. But if those don't meet, neither may the
    /// names in them.
    fn items_covered(&mut self, at: usize) {
        let seen = self.seen;
        let words = |item: usize| {
            let things = seen.things_in(item).iter();
            things.filter(|thing| matches!(thing.kind, Kind::Words(_)))
        };
        let items: Vec<(usize, Rect)> = children(seen.elements, at)
            .filter(|child| seen.elements[*child].view.item.is_some())
            .map(|item| {
                (
                    item,
                    words(item).fold(Rect::EMPTY, |all, thing| all.union(thing.rect)),
                )
            })
            .collect();
        for (index, (one, all)) in items.iter().enumerate() {
            for (other, others) in &items[index + 1..] {
                if !meet(*all, *others)
                    || meet(seen.elements[*one].rect, seen.elements[*other].rect)
                {
                    continue;
                }
                let both = words(*one)
                    .find_map(|a| Some((*a, *words(*other).find(|b| meet(a.rect, b.rect))?)));
                if let Some((a, b)) = both {
                    self.lie_on_each_other(a, b);
                }
            }
        }
    }

    /// Whether nothing between them has a place of its own.
    fn is_laid_out(&self, inner: usize, outer: usize) -> bool {
        self.seen
            .around(inner)
            .take_while(|at| *at != outer)
            .all(|at| self.seen.elements[at].lay.place.is_none())
    }

    fn lie_on_each_other(&mut self, a: Thing, b: Thing) {
        let place = a.rect.intersect(b.rect);
        let words = |thing: Thing| match thing.kind {
            Kind::Words(words) => self.seen.words[words].text.said(),
            _ => "",
        };
        let other = match words(b) {
            "" => self.seen.name(b.element),
            words => format!("“{words}”"),
        };
        let what = format!(
            "and {other} lie on each other, {} × {} px",
            place.width, place.height
        );
        // Saying it at one of the two is enough.
        if !self.is_meant(Flaw::Covered, b.element) {
            let said = words(a);
            self.note(Flaw::Covered, a.element, said, place, what);
        }
    }

    fn crowded(&mut self) {
        let seen = self.seen;
        let gap = (GAP * seen.scale).round() as i32;
        for (index, left) in seen.words.iter().enumerate() {
            for (other, right) in seen.words.iter().enumerate() {
                let (Some(a), Some(b)) = (left.lines.first(), right.lines.first()) else {
                    continue;
                };
                let between = b.x - a.right();
                if index == other
                    || left.element == right.element
                    || !(-1..gap).contains(&between)
                    || (left.base - right.base).abs() > self.near
                    || left.ink.intersect(left.clip).is_empty()
                    || right.ink.intersect(right.clip).is_empty()
                    || !left.text.said().ends_with(char::is_alphanumeric)
                    || !right.text.said().starts_with(char::is_alphanumeric)
                    || left.text.is_cut()
                {
                    continue;
                }
                let what = format!("and “{}” stand together like one word", right.text.said());
                self.note(
                    Flaw::Crowded,
                    left.element,
                    left.text.said(),
                    a.union(*b),
                    what,
                );
            }
        }
    }

    fn outside(&mut self) {
        let seen = self.seen;
        for (at, element) in seen.elements.iter().enumerate() {
            let pictures = seen.things_in(at).iter();
            let mut pictures = pictures.take_while(|thing| thing.element == at);
            let has_picture = pictures.any(|thing| thing.kind == Kind::Picture);
            if element.rect.is_empty()
                || element.parent.is_none()
                || !(seen.is_used(at) || seen.boxes[at].is_some() || has_picture)
            {
                continue;
            }
            let limit = seen.reach(at, false);
            let (by, side) = beyond(element.rect, limit);
            // Of two that reach out, the one inside does because of the other one.
            let inherited = element.parent.is_some_and(|parent| {
                let rect = seen.elements[parent].rect;
                rect.contains_rect(element.rect) && beyond(rect, seen.reach(parent, false)).0 > 0
            });
            // Columns that fill a list exactly are rounded one by one. At the edge of a window, a pixel is a line that is gone.
            let at_window =
                limit.right() == seen.window.right() && limit.bottom() == seen.window.bottom();
            let rounded = i32::from(seen.scale.fract() != 0.0 && !at_window);
            if by > rounded && !inherited {
                let what = match element.rect.intersect(limit).is_empty() {
                    true => "is out of sight, and no scrolling leads there".to_string(),
                    false => format!("reaches {by} px too far {side}"),
                };
                self.note(Flaw::Outside, at, "", element.rect, what);
            }
        }
        for words in &seen.words {
            let own = &seen.elements[words.element];
            if own.scroll.is_some() || own.rect.is_empty() || seen.is_written_in(words.element) {
                continue;
            }
            let shown = words.ink.intersect(words.clip);
            if shown.is_empty() {
                continue;
            }
            let air = (AIR * seen.scale).round() as i32;
            let right = words.ink.right() - own.rect.right();
            let wider = right.max(own.rect.x - words.ink.x);
            let box_around = seen.box_around(words.element);
            let (by, side) = box_around.map_or((0, ""), |around| beyond(shown, around));
            if wider > air || by > air {
                let what = match wider > air {
                    true => format!("is {wider} px wider than its place"),
                    false => format!("reaches {by} px out of the box around it {side}"),
                };
                self.note(
                    Flaw::Outside,
                    words.element,
                    words.text.said(),
                    words.ink,
                    what,
                );
            }
        }
    }

    fn crooked(&mut self) {
        let seen = self.seen;
        let lines = self.lines();
        for at in 0..seen.elements.len() {
            if !matches!(seen.flow(at), Flow::Row | Flow::Grid) {
                continue;
            }
            let words: Vec<&Words> = seen
                .laid_out_in(at)
                .filter_map(|child| match lines[child] {
                    Line::One(words) => Some(&seen.words[words]),
                    _ => None,
                })
                .filter(|words| !words.ink.intersect(words.clip).is_empty())
                .collect();
            for (index, own) in words.iter().enumerate() {
                // Larger letters stand lower in the middle of a row, and that looks right.
                let near = words.iter().enumerate().filter(|(other, words)| {
                    *other != index
                        && (words.text.letter_size() - own.text.letter_size()).abs() < 0.5
                        && (words.base - own.base).abs() <= self.near
                });
                let bases: Vec<i32> = near.map(|(_, words)| words.base).collect();
                let count = |base: i32| bases.iter().filter(|other| **other == base).count();
                let Some(line) = bases
                    .iter()
                    .copied()
                    .max_by_key(|base| (count(*base), -base))
                else {
                    continue;
                };
                // The one that most of the others don't agree with. Of two, the second one.
                let by = own.base - line;
                let (with, without) = (count(own.base) + 1, count(line));
                if by != 0 && (without > with || without == with && index > 0) {
                    let direction = if by > 0 { "lower" } else { "higher" };
                    let what = format!(
                        "stands {} px {direction} than the words beside it",
                        by.abs()
                    );
                    self.note(Flaw::Crooked, own.element, own.text.said(), own.ink, what);
                }
            }
        }
    }

    /// The line on which all words of each element stand, if there is only one.
    fn lines(&self) -> Vec<Line> {
        let seen = self.seen;
        let mut lines = vec![Line::None; seen.elements.len()];
        // From the back, so that children come before their parents.
        for at in (0..lines.len()).rev() {
            let mut line = match seen.words_of[at].as_slice() {
                [] => Line::None,
                [words] if seen.words[*words].lines.len() == 1 => Line::One(*words),
                _ => Line::Many,
            };
            let below = seen.flow(at) == Flow::Column;
            for child in seen.laid_out_in(at) {
                line = match (line, lines[child]) {
                    (line, Line::None) => line,
                    (Line::None, line) => line,
                    (Line::One(first), Line::One(_)) if !below => Line::One(first),
                    _ => Line::Many,
                };
            }
            lines[at] = line;
        }
        lines
    }

    fn ragged(&mut self) {
        let seen = self.seen;
        for at in 0..seen.elements.len() {
            let is_list = seen.around(at).any(|at| {
                let element = &seen.elements[at];
                element.view.item.is_some()
                    || matches!(
                        seen.role(at),
                        Some(Kit::List | Kit::Menu | Kit::Tree | Kit::ListBox)
                    )
            });
            if seen.flow(at) != Flow::Column || is_list {
                continue;
            }
            let mut before: Option<(Edge, Edge)> = None;
            for child in seen.laid_out_in(at) {
                let mut edges = Vec::new();
                self.edges(child, &mut edges);
                let left = edges.iter().min_by_key(|edge| edge.rect.x);
                let right = edges.iter().max_by_key(|edge| edge.rect.right());
                let (Some(left), Some(right)) = (left.copied(), right.copied()) else {
                    continue;
                };
                if let Some((left_before, right_before)) = before.replace((left, right)) {
                    self.compare(left, left_before, true);
                    self.compare(right, right_before, false);
                }
            }
        }
    }

    /// The outermost boxes in here.
    fn edges(&self, at: usize, all: &mut Vec<Edge>) {
        if let Some(rect) = self.seen.boxes[at] {
            all.push(Edge { element: at, rect });
            return;
        }
        for child in self.seen.laid_out_in(at) {
            self.edges(child, all);
        }
    }

    fn compare(&mut self, own: Edge, above: Edge, left: bool) {
        let edges = |edge: Edge| match left {
            true => (edge.rect.x, edge.rect.right()),
            false => (edge.rect.right(), edge.rect.x),
        };
        let ((own_edge, own_end), (edge, end)) = (edges(own), edges(above));
        let by = own_edge - edge;
        // As wide as its words. Its other edge is the one that counts.
        let button = |edge: Edge| self.seen.role(edge.element) == Some(Kit::Button);
        // A single pixel is what lines and frames differ by, also in the design.
        let least = self.seen.scale.round() as i32;
        let is_near = by.abs() > least && by.abs() <= self.near;
        if !is_near
            || own_end == end && (button(own) || button(above))
            || self.is_meant(Flaw::Ragged, above.element)
        {
            return;
        }
        let what = format!(
            "{} {} px further {} than {} above it",
            if left { "begins" } else { "ends" },
            by.abs(),
            if by > 0 { "right" } else { "left" },
            self.seen.name(above.element),
        );
        self.note(Flaw::Ragged, own.element, "", own.rect, what);
    }

    fn scrolls(&mut self, plain: &Win) {
        let seen = self.seen;
        for (at, element) in seen.elements.iter().enumerate() {
            let (Some(scroll), Some(scrolled)) = (element.view.scroll, &element.scroll) else {
                continue;
            };
            // A field or a long text scrolls the words that it draws itself, and those may be of any length.
            let has_words = element.end == at + 1 || !seen.words_of[at].is_empty();
            if scrolled.port.is_empty() || has_words {
                continue;
            }
            let little = (LITTLE * seen.scale) as i32;
            // Up to there no bar comes up, so nobody sees that it can scroll.
            let (most, rounded) = (scrolled.most(), rounded(seen.scale));
            let mut what = None;
            if scroll.across && most.x > rounded.x {
                let (last, right) = self.furthest_right(at);
                let empty = scrolled.port.right() + most.x - right;
                if empty > 1 {
                    what = Some(format!(
                        "scrolls {empty} px to the right, where there is nothing"
                    ));
                } else if most.x < little && seen.words_of[last].is_empty() {
                    // The line of a text may be a little too long. Boxes are as wide as somebody made them.
                    what = Some(format!("scrolls only {} px to the right", most.x));
                }
            }
            // Down, any list can be a little too long, and one that takes the room that is left can just fit at 100%. But if
            // somebody made it as high as what is in it, that has to be so at every scale.
            let is_made_to_fit = element.lay.grow.unwrap_or(0.0) == 0.0;
            let mut others = plain.elements.iter();
            let same = others.find(|other| other.key == element.key);
            let fits = same.and_then(|same| same.scroll);
            if scroll.down
                && is_made_to_fit
                && (rounded.y + 1..little).contains(&most.y)
                && fits.is_some_and(|plain| plain.most().y == 0)
            {
                what = Some(format!(
                    "scrolls {} px down, although all of it fits at 100%",
                    most.y
                ));
            }
            if let Some(what) = what {
                self.note(Flaw::Scrolls, at, "", scrolled.port, what);
            }
        }
    }

    /// What reaches furthest to the right of all that the layout has put in here, and where it ends.
    fn furthest_right(&self, at: usize) -> (usize, i32) {
        let seen = self.seen;
        let mut last = (at, seen.elements[at].rect.x);
        let mut next = at + 1;
        while next < seen.elements[at].end {
            let own = &seen.elements[next];
            // Not the strip at the edge of a column that can be pulled, which nobody sees.
            let is_hidden = own.lay.place.is_some()
                && own.view.item.is_none()
                && seen.things_in(next).is_empty();
            if is_hidden {
                next = own.end;
                continue;
            }
            if own.rect.right() >= last.1 {
                last = (next, own.rect.right());
            }
            next += 1;
        }
        last
    }
}

/// Whether they share more than an edge.
fn meet(a: Rect, b: Rect) -> bool {
    let both = a.intersect(b);
    both.width > 1 && both.height > 1
}

#[derive(Clone, Copy)]
enum Line {
    None,
    /// The words with this number.
    One(usize),
    Many,
}

#[derive(Clone, Copy)]
struct Edge {
    element: usize,
    rect: Rect,
}
