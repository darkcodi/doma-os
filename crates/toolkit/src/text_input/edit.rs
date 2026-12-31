//! Editing: what a field remembers between two pictures, and what keys, the mouse and input methods do to its text.
//!
//! The text belongs to the app. A field keeps a copy to work on, tells the app about every change, and takes over what
//! the app then shows, so an app can refuse or correct what is typed.

use std::{borrow::Cow, ops::Range, rc::Rc, time::Duration};

use super::{
    history::{History, Kind, Step},
    sheet::{Hand, Lines, Page, Sheet, Spot, To, Written},
};
use crate::{
    app::MenuItem,
    control::{Input, InputCx, MeasureCx, MenuPlace, TextArea},
    event::{Key, KeyPress, MouseButton, Value, What},
    geometry::{Point, Rect},
    view::Words,
};

/// What a kind of field allows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Rules {
    /// Shows dots, and never gives the text away.
    pub secret: bool,
    /// The text can be selected and copied, not changed.
    pub fixed: bool,
    /// `Return` begins a new line.
    pub lines: bool,
    /// It is mostly replaced as a whole, as an address is.
    pub whole: bool,
    /// `Tab` is a letter, and doesn't lead to the next control.
    pub tabs: bool,
}

/// A text that can be edited: that of a field, or a [`Book`](super::book::Book).
pub(super) trait Text: Default {
    fn len(&self) -> usize;
    fn piece(&self, range: Range<usize>) -> Cow<'_, str>;
    fn change(&mut self, range: Range<usize>, with: &str);
    /// The nearest place at or before this one that is between two letters.
    fn fit(&self, index: usize) -> usize;
    /// Calls `ask` with the lines of what shows.
    fn with_lines<R>(
        edit: &mut Edit<Self>,
        rules: Rules,
        hand: Hand,
        cx: &mut MeasureCx,
        ask: impl FnOnce(&dyn Lines, &mut MeasureCx) -> R,
    ) -> R;
}

impl Text for String {
    fn len(&self) -> usize {
        self.as_str().len()
    }

    fn piece(&self, range: Range<usize>) -> Cow<'_, str> {
        Cow::Borrowed(&self[range])
    }

    fn change(&mut self, range: Range<usize>, with: &str) {
        self.replace_range(range, with);
    }

    fn fit(&self, index: usize) -> usize {
        self.floor_char_boundary(index)
    }

    fn with_lines<R>(
        edit: &mut Edit,
        rules: Rules,
        hand: Hand,
        cx: &mut MeasureCx,
        ask: impl FnOnce(&dyn Lines, &mut MeasureCx) -> R,
    ) -> R {
        let sheet = edit.sheet(rules, hand, cx);
        let shown = edit.shown(rules);
        ask(
            &Written {
                text: &shown,
                sheet: &sheet,
            },
            cx,
        )
    }
}

/// What a field remembers.
#[derive(Debug, Default)]
pub(super) struct Edit<T = String> {
    /// It got the keyboard or something new to show, and nobody has clicked or typed in it since.
    pub fresh: bool,
    pub text: T,
    /// What the app showed last.
    seen: Option<Words>,
    pub anchor: usize,
    pub head: Spot,
    /// Where `Up` and `Down` are going, from the left.
    goal: Option<i32>,
    pub history: History,
    /// What an input method shows before it is final, and the cursor in it.
    pub preedit: Option<(String, Option<(usize, usize)>)>,
    /// Counts changes of what shows, so that lines are only made anew when needed.
    pub version: u64,
    sheet: Option<(Made, Rc<Sheet>)>,
    /// Where the text begins, in pixels from the control's corner, and the part of the control it shows in.
    pub origin: Point,
    pub port: Rect,
    /// How far a single line is scrolled.
    pub scroll: i32,
    /// The room for lines in a text of many lines.
    pub width: i32,
    drag: Option<Drag>,
    /// The window lost the keyboard, not the field.
    away: bool,
    /// It had the keyboard before.
    visited: bool,
    /// What the app shows next completes what was typed, so whoever types goes on behind it.
    pub completes: bool,
}

/// What lines were made for: the version of the text, where something unfinished is in it, how it is written, the bits of the
/// scale, and whether dots stand for the letters, which are longer than most of them.
type Made = (u64, Option<usize>, Hand, u32, bool);

/// A press that selects as long as it is held.
#[derive(Debug, Clone)]
struct Drag {
    /// The first word or line. Empty for single letters.
    from: Range<usize>,
    grain: u32,
    /// Where the pointer is, from the control's corner.
    at: Point,
}

/// How often the text moves on while the button is held outside of it.
const ONWARD: Duration = Duration::from_millis(50);

/// The menu of every field.
const UNDO: &str = "text.undo";
const CUT: &str = "text.cut";
const COPY: &str = "text.copy";
const PASTE: &str = "text.paste";
const ALL: &str = "text.select-all";

/// The dot that stands for a letter of a password.
const DOT: &str = "•";

impl Edit {
    /// The same, and what was selected at first is so again as soon as the app shows other words: they are about something else.
    /// Unless somebody has typed since: then the app has only corrected that, such as a capital letter to a small one.
    pub fn follow_first(
        &mut self,
        shown: &Words,
        settled: bool,
        rules: Rules,
        first: Option<&Range<usize>>,
    ) {
        let before = self.version;
        let typed = self.seen.as_ref().is_some_and(|seen| **seen != *self.text);
        self.follow(shown, settled, rules);
        if let Some(first) = first.filter(|_| self.version != before && !typed) {
            self.select(self.fit(first.start), self.fit(first.end));
        }
    }

    /// What was typed is finished, so other words are about something else.
    pub fn done(&mut self) {
        self.seen = Some(self.text.as_str().into());
    }

    /// Takes over what the app shows. `settled` means that the app has seen every change that was made here.
    pub fn follow(&mut self, shown: &Words, settled: bool, rules: Rules) {
        let completes = std::mem::take(&mut self.completes);
        if **shown == *self.text {
            self.seen = Some(shown.clone());
            return;
        }
        if !settled && self.seen.as_ref() == Some(shown) {
            // The app doesn't know yet what was typed since.
            return;
        }
        // Who writes goes on at the end of what the app wrote, unless the cursor was somewhere on purpose. Who reads
        // begins at the beginning, and stays where they are when more is added.
        let reads = rules.fixed && rules.lines;
        let at_end = !reads && (self.seen.is_none() || self.head.index == self.text.len());
        self.seen = Some(shown.clone());
        self.text = shown.to_string();
        self.history.forget();
        self.version += 1;
        if rules.whole && !completes {
            self.select(0, self.text.len());
            self.fresh = true;
        } else if at_end || completes {
            self.select(self.text.len(), self.text.len());
        } else {
            let (anchor, head) = (self.fit(self.anchor), self.fit(self.head.index));
            self.select(anchor, head);
        }
    }

    /// Leaves what is written as it is, although the app shows this.
    pub fn stay(&mut self, shown: &Words) {
        self.seen = Some(shown.clone());
    }

    /// Whether a person ever changed something here.
    pub fn was_used(&self) -> bool {
        self.seen.is_some()
    }

    /// What is written in the field, with dots for a password and with what the input method has so far.
    pub fn shown(&self, rules: Rules) -> Cow<'_, str> {
        if rules.secret {
            return Cow::Owned(DOT.repeat(self.text.chars().count()));
        }
        match &self.preedit {
            Some((preedit, _)) => {
                let (before, after) = self.text.split_at(self.head.index);
                Cow::Owned([before, preedit, after].concat())
            }
            None if !rules.lines && self.text.contains(['\n', '\r']) => {
                Cow::Owned(self.text.replace(['\n', '\r'], " "))
            }
            None => Cow::Borrowed(&self.text),
        }
    }

    /// The lines of what shows, from the last time if nothing changed.
    pub fn sheet(&mut self, rules: Rules, hand: Hand, cx: &mut MeasureCx) -> Rc<Sheet> {
        let unfinished = self.preedit.is_some().then_some(self.head.index);
        let written = (
            self.version,
            unfinished,
            hand,
            cx.scale().to_bits(),
            rules.secret,
        );
        if let Some((own, sheet)) = &self.sheet
            && *own == written
        {
            return sheet.clone();
        }
        let sheet = Rc::new(Sheet::make(&self.shown(rules), hand, cx));
        self.sheet = Some((written, sheet.clone()));
        sheet
    }
}

impl<T: Text> Edit<T> {
    /// The nearest place before this one that is between two letters.
    pub fn fit(&self, index: usize) -> usize {
        self.text.fit(index)
    }

    pub fn select(&mut self, anchor: usize, head: usize) {
        self.anchor = anchor;
        self.head = Spot::at(head);
        self.goal = None;
    }

    pub fn selected(&self) -> Range<usize> {
        self.anchor.min(self.head.index)..self.anchor.max(self.head.index)
    }

    /// From a place in the text to the same place in what shows.
    pub fn to_shown(&self, spot: Spot, rules: Rules) -> Spot {
        let index = if rules.secret {
            self.text.piece(0..spot.index).chars().count() * DOT.len()
        } else if let Some((preedit, _)) = self
            .preedit
            .as_ref()
            .filter(|_| spot.index > self.head.index)
        {
            spot.index + preedit.len()
        } else {
            spot.index
        };
        Spot { index, ..spot }
    }

    fn of_shown(&self, spot: Spot, rules: Rules) -> Spot {
        let index = if rules.secret {
            let letters = spot.index / DOT.len();
            let text = self.text.piece(0..self.text.len());
            let at = text.char_indices().nth(letters).map(|(at, _)| at);
            at.unwrap_or(text.len())
        } else if let Some((preedit, _)) = &self.preedit {
            let from = self.head.index;
            if spot.index <= from {
                spot.index
            } else {
                spot.index.saturating_sub(preedit.len()).max(from)
            }
        } else {
            spot.index
        };
        Spot { index, ..spot }
    }

    /// The cursor in what shows: in the middle of the preedit, if there is one.
    pub fn caret_spot(&self, rules: Rules) -> Spot {
        let mut spot = self.to_shown(self.head, rules);
        // A password shows nothing of it.
        if let Some((preedit, cursor)) = self.preedit.as_ref().filter(|_| !rules.secret) {
            spot.index += cursor.map_or(preedit.len(), |(_, end)| end.min(preedit.len()));
        }
        spot
    }

    /// The selected part of what shows.
    pub fn selected_shown(&self, rules: Rules) -> Range<usize> {
        let range = self.selected();
        let start = self.to_shown(Spot::at(range.start), rules).index;
        start..self.to_shown(Spot::at(range.end), rules).index
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// The part of what shows that isn't final yet.
    pub fn unfinished(&self, rules: Rules) -> Option<Range<usize>> {
        let (preedit, _) = self.preedit.as_ref().filter(|_| !rules.secret)?;
        Some(self.head.index..self.head.index + preedit.len())
    }

    /// The cursor, in pixels from the corner of the text.
    pub fn caret(&mut self, rules: Rules, hand: Hand, cx: &mut MeasureCx) -> Rect {
        let spot = self.caret_spot(rules);
        T::with_lines(self, rules, hand, cx, |lines, cx| {
            Page { lines, hand, cx }.caret(spot)
        })
    }

    /// Asks a question about places in what shows, and translates the answer.
    fn ask(
        &mut self,
        rules: Rules,
        hand: Hand,
        cx: &mut MeasureCx,
        ask: impl FnOnce(&mut Page, Spot) -> Spot,
    ) -> Spot {
        let from = self.to_shown(self.head, rules);
        let found = T::with_lines(self, rules, hand, cx, |lines, cx| {
            ask(&mut Page { lines, hand, cx }, from)
        });
        self.of_shown(found, rules)
    }

    /// Puts a text in the place of another. Everything that changes the text goes through here.
    pub fn replace(&mut self, range: Range<usize>, with: &str, kind: Kind, rules: Rules) {
        let step = Step {
            at: range.start,
            removed: self.text.piece(range.clone()).into_owned(),
            added: with.to_string(),
            before: (self.anchor, self.head.index),
            state: 0,
        };
        let end = range.start + with.len();
        self.text.change(range, with);
        self.version += 1;
        self.select(end, end);
        // Nobody should find a password in a list of steps.
        if !rules.secret {
            self.history.add(step, kind);
        }
    }

    /// Types over what is selected.
    pub fn insert(&mut self, text: &str, kind: Kind, rules: Rules) {
        let text: String = if rules.lines {
            text.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            // A line that was copied with its end is still one line.
            text.trim_end_matches(['\n', '\r'])
                .replace("\r\n", " ")
                .replace(['\n', '\r', '\t'], " ")
        };
        let text: String = text
            .chars()
            .filter(|letter| !letter.is_control() || matches!(letter, '\n' | '\t'))
            .collect();
        if !text.is_empty() {
            self.replace(self.selected(), &text, kind, rules);
        }
    }

    pub fn step_back(&mut self, redo: bool) -> bool {
        let step = if redo {
            self.history.redo()
        } else {
            self.history.undo()
        };
        let Some(step) = step else { return false };
        let (old, new) = if redo {
            (&step.removed, &step.added)
        } else {
            (&step.added, &step.removed)
        };
        self.text.change(step.at..step.at + old.len(), new);
        self.version += 1;
        if redo {
            let end = step.at + new.len();
            self.select(end, end);
        } else {
            self.select(step.before.0, step.before.1);
        }
        true
    }

    fn preedit(&mut self, text: &str, cursor: Option<(usize, usize)>, rules: Rules) {
        let selected = self.selected();
        if !text.is_empty() && !selected.is_empty() {
            self.replace(selected, "", Kind::Other, rules);
        }
        self.preedit = (!text.is_empty()).then(|| (text.to_string(), cursor));
        self.version += 1;
        // The pointer would take the word along.
        self.drag = None;
    }

    /// Makes what an input method has so far a part of the text, where it is. True if there was something.
    pub fn finish(&mut self, rules: Rules) -> bool {
        let Some((unfinished, _)) = self.preedit.take() else {
            return false;
        };
        self.version += 1;
        self.insert(&unfinished, Kind::Typing, rules);
        true
    }
}

/// What a key does in a text.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Deed {
    Go(To),
    Up,
    Down,
    PageUp,
    PageDown,
    Erase(To),
    Insert(String),
    All,
    Cut,
    Copy,
    Paste,
    Undo,
    Redo,
}

/// `None` for keys that mean nothing in a field, so that others get them.
fn deed(press: &KeyPress, rules: Rules) -> Option<Deed> {
    let mods = press.mods;
    if mods.logo {
        return None;
    }
    let plain = !mods.ctrl && !mods.alt;
    let word = mods.ctrl && !mods.alt;
    if !plain && !word {
        // Commands of the desktop have `Alt`: `Alt+C` copies, as in every menu.
        return if mods.ctrl { None } else { command(press) };
    }
    Some(match press.key {
        Key::Left if word => Deed::Go(To::WordLeft),
        Key::Right if word => Deed::Go(To::WordRight),
        Key::Left => Deed::Go(To::Left),
        Key::Right => Deed::Go(To::Right),
        Key::Home if word => Deed::Go(To::Start),
        Key::End if word => Deed::Go(To::End),
        Key::Home => Deed::Go(To::LineStart),
        Key::End => Deed::Go(To::LineEnd),
        Key::Up if rules.lines && plain => Deed::Up,
        Key::Down if rules.lines && plain => Deed::Down,
        Key::PageUp if rules.lines && plain => Deed::PageUp,
        Key::PageDown if rules.lines && plain => Deed::PageDown,
        Key::Insert if word => Deed::Copy,
        Key::Insert if mods.shift => Deed::Paste,
        Key::Delete if mods.shift && plain => Deed::Cut,
        Key::Backspace => Deed::Erase(if word { To::WordLeft } else { To::Left }),
        Key::Delete => Deed::Erase(if word { To::WordRight } else { To::Right }),
        Key::Return if rules.lines && !rules.fixed && plain => Deed::Insert("\n".into()),
        Key::Tab if rules.tabs && plain && !mods.shift => Deed::Insert("\t".into()),
        Key::Tab if rules.lines && !rules.fixed && word => Deed::Insert("\t".into()),
        _ if word => return command(press),
        _ => Deed::Insert(press.text.clone()?),
    })
}

fn command(press: &KeyPress) -> Option<Deed> {
    let letter = match press.key {
        Key::Char(letter) if letter.is_ascii_alphabetic() => letter,
        Key::Char(_) => press.latin?,
        _ => return None,
    };
    Some(match (letter, press.mods.shift) {
        ('a', false) => Deed::All,
        ('x', false) => Deed::Cut,
        ('c', false) => Deed::Copy,
        ('v', false) => Deed::Paste,
        ('z', false) => Deed::Undo,
        ('z', true) | ('y', false) => Deed::Redo,
        _ => return None,
    })
}

/// What most fields tell the app: the whole text.
pub(super) fn tell_text(text: &str, cx: &mut InputCx) {
    cx.tell(What::Change(Value::Text(text.to_string())));
}

/// Handles input for a control that shows a text, and calls `tell` if that changed it. True if the control took it.
pub(super) fn input(
    shown: &Words,
    rules: Rules,
    hand: Hand,
    first: Option<&Range<usize>>,
    input: &Input,
    cx: &mut InputCx,
    tell: impl FnOnce(&str, &mut InputCx),
) -> bool {
    let mut edit = std::mem::take(cx.state::<Edit>());
    edit.follow_first(shown, false, rules, first);
    let before = edit.text.clone();
    let taken = handle(&mut edit, rules, hand, first, input, cx);
    if edit.text != before {
        edit.fresh = false;
        tell(&edit.text, cx);
    }
    if taken && cx.is_focused() && !matches!(input, Input::Blur) {
        let caret = edit
            .caret(rules, hand, &mut cx.measure())
            .translate(edit.origin.x, edit.origin.y);
        if matches!(
            input,
            Input::Key(_) | Input::Paste(_) | Input::Commit { .. } | Input::Preedit { .. }
        ) || edit.drag.is_some()
        {
            super::keep_in_view(edit.port, caret, rules, cx);
        }
        if !rules.fixed {
            let (around, at) = if rules.secret {
                (String::new(), 0)
            } else {
                (edit.text.clone(), edit.head.index)
            };
            cx.text_area(Some(TextArea {
                cursor: caret,
                around,
                at,
                password: rules.secret,
            }));
        }
    }
    *cx.state::<Edit>() = edit;
    taken
}

pub(super) fn handle<T: Text>(
    edit: &mut Edit<T>,
    rules: Rules,
    hand: Hand,
    first: Option<&Range<usize>>,
    input: &Input,
    cx: &mut InputCx,
) -> bool {
    match input {
        Input::Focus => {
            let returned = std::mem::take(&mut edit.away);
            let new = !std::mem::replace(&mut edit.visited, true);
            if let Some(first) = first.filter(|_| new) {
                let (start, end) = (edit.fit(first.start), edit.fit(first.end));
                edit.select(start, end);
            } else if !returned && (rules.whole || !rules.lines) {
                // Typing replaces what is there. A click puts the cursor somewhere right after this.
                edit.select(0, edit.text.len());
            }
            edit.fresh |= !returned;
            true
        }
        Input::Blur => {
            edit.away = !cx.window_is_active();
            edit.drag = None;
            edit.history.pause();
            if edit.preedit.take().is_some() {
                edit.version += 1;
            }
            cx.text_area(None);
            true
        }
        Input::Press { button, at, count } => {
            if *button == MouseButton::Middle {
                return false;
            }
            if edit.finish(rules) {
                // The input method begins anew at the next place. It is told about that below.
                cx.text_area(None);
            }
            match button {
                MouseButton::Left => press(edit, rules, hand, *at, *count, cx),
                _ => {
                    let spot = near(edit, rules, hand, *at, cx);
                    let selected = edit.selected();
                    if !(selected.start..=selected.end).contains(&spot.index) {
                        edit.select(spot.index, spot.index);
                    }
                    let items = menu(edit, rules);
                    cx.open_menu(items, MenuPlace::At(*at));
                }
            }
            true
        }
        Input::Move { at } => {
            let Some(drag) = &mut edit.drag else {
                return false;
            };
            drag.at = *at;
            select_to(edit, rules, hand, *at, cx);
            if !edit.port.contains(*at) {
                cx.wake_after(ONWARD);
            }
            true
        }
        Input::Wake => {
            let Some(drag) = &edit.drag else { return false };
            let (at, before) = (drag.at, edit.head);
            if !edit.port.contains(at) {
                // At least one letter or line further each time.
                let line = edit.caret(rules, hand, &mut cx.measure()).height;
                select_to(edit, rules, hand, beyond(edit.port, at, line), cx);
                if edit.head != before {
                    cx.wake_after(ONWARD);
                }
            }
            true
        }
        Input::Release { .. } | Input::Lost => {
            edit.drag = None;
            true
        }
        Input::Key(press) => {
            let Some(deed) = deed(press, rules) else {
                return false;
            };
            // While an input method writes, the keys it lets through mean nothing here.
            edit.preedit.is_some() || act(edit, rules, hand, deed, press.mods.shift, cx)
        }
        Input::Unused(press) if press.key == Key::Return && !rules.fixed => {
            if rules.whole {
                // The next one replaces it, whether somebody clicks first or not.
                edit.select(0, edit.text.len());
                edit.fresh = true;
            }
            cx.tell(What::Submit);
            true
        }
        Input::Unused(press) if press.key == Key::Escape => {
            cx.tell(What::Cancel);
            true
        }
        Input::Chosen(item) => {
            let deed = match menu(edit, rules).get(*item).map(|item| item.id.as_str()) {
                Some(UNDO) => Deed::Undo,
                Some(CUT) => Deed::Cut,
                Some(COPY) => Deed::Copy,
                Some(PASTE) => Deed::Paste,
                Some(ALL) => Deed::All,
                _ => return false,
            };
            act(edit, rules, hand, deed, false, cx);
            true
        }
        Input::Paste(text) if !rules.fixed => {
            edit.insert(text, Kind::Other, rules);
            true
        }
        Input::Preedit { text, cursor } if !rules.fixed => {
            edit.preedit(text, *cursor, rules);
            true
        }
        Input::Commit {
            text,
            delete_before,
            delete_after,
        } if !rules.fixed => {
            if edit.preedit.take().is_some() {
                edit.version += 1;
            }
            let from = edit.fit(edit.head.index.saturating_sub(*delete_before));
            let to = edit.fit(
                edit.head
                    .index
                    .saturating_add(*delete_after)
                    .min(edit.text.len()),
            );
            if (*delete_before, *delete_after) != (0, 0) && from < to {
                edit.replace(from..to, "", Kind::Other, rules);
            }
            edit.insert(text, Kind::Typing, rules);
            true
        }
        _ => false,
    }
}

fn near<T: Text>(
    edit: &mut Edit<T>,
    rules: Rules,
    hand: Hand,
    at: Point,
    cx: &mut InputCx,
) -> Spot {
    let (x, y) = (at.x - edit.origin.x, at.y - edit.origin.y);
    edit.ask(rules, hand, &mut cx.measure(), |page, _| page.near(x, y))
}

/// A place outside of what shows, at least this far. To each side that it isn't outside of, it stays where it is.
fn beyond(port: Rect, at: Point, far: i32) -> Point {
    let outside = |at: i32, from: i32, to: i32| {
        if at < from {
            at.min(from - far)
        } else if at >= to {
            at.max(to + far)
        } else {
            at
        }
    };
    Point::new(
        outside(at.x, port.x, port.right()),
        outside(at.y, port.y, port.bottom()),
    )
}

/// Selects from where the button was pressed to the place where the pointer is.
fn select_to<T: Text>(edit: &mut Edit<T>, rules: Rules, hand: Hand, at: Point, cx: &mut InputCx) {
    let Some(Drag { from, grain, .. }) = edit.drag.clone() else {
        return;
    };
    let to = self::grain(edit, rules, hand, at, grain, cx);
    if to.start < from.start {
        edit.select(from.end, to.start);
    } else {
        edit.select(from.start, to.end);
    }
    if grain == 1 {
        edit.head = near(edit, rules, hand, at, cx);
    }
}

/// The letters, word or line at a point, for a click, a double-click and a triple one.
fn grain<T: Text>(
    edit: &mut Edit<T>,
    rules: Rules,
    hand: Hand,
    at: Point,
    count: u32,
    cx: &mut InputCx,
) -> Range<usize> {
    let spot = near(edit, rules, hand, at, cx);
    match count {
        1 => spot.index..spot.index,
        2 if !rules.secret => {
            let (x, y) = (at.x - edit.origin.x, at.y - edit.origin.y);
            T::with_lines(edit, rules, hand, &mut cx.measure(), |lines, cx| {
                Page { lines, hand, cx }.word(x, y)
            })
        }
        _ if rules.lines => T::with_lines(edit, rules, hand, &mut cx.measure(), |lines, _| {
            let line = lines.line_of(spot.index);
            let end = if line + 1 < lines.count() {
                lines.line(line + 1).range.start
            } else {
                lines.end()
            };
            lines.line(line).range.start..end
        }),
        _ => 0..edit.text.len(),
    }
}

fn press<T: Text>(
    edit: &mut Edit<T>,
    rules: Rules,
    hand: Hand,
    at: Point,
    count: u32,
    cx: &mut InputCx,
) {
    edit.history.pause();
    let spot = near(edit, rules, hand, at, cx);
    if count == 1 && cx.mods().shift {
        let anchor = edit.anchor;
        edit.select(anchor, spot.index);
        edit.drag = Some(Drag {
            from: anchor..anchor,
            grain: 1,
            at,
        });
        return;
    }
    let grain = count.clamp(1, 3);
    let from = self::grain(edit, rules, hand, at, grain, cx);
    edit.select(from.start, from.end);
    if grain == 1 {
        edit.head = spot;
    }
    edit.drag = Some(Drag { from, grain, at });
}

pub(super) fn act<T: Text>(
    edit: &mut Edit<T>,
    rules: Rules,
    hand: Hand,
    deed: Deed,
    extend: bool,
    cx: &mut InputCx,
) -> bool {
    let changes = matches!(
        deed,
        Deed::Erase(_) | Deed::Insert(_) | Deed::Cut | Deed::Paste | Deed::Undo | Deed::Redo
    );
    if changes && rules.fixed {
        return false;
    }
    let selected = edit.selected();
    match deed {
        Deed::Go(to) => {
            edit.history.pause();
            let sideways = matches!(to, To::Left | To::Right);
            if sideways && !extend && !selected.is_empty() {
                let end = if to == To::Left {
                    selected.start
                } else {
                    selected.end
                };
                edit.select(end, end);
                return true;
            }
            let to = match to {
                // The words of a password are nobody's business.
                To::WordLeft if rules.secret => To::Start,
                To::WordRight if rules.secret => To::End,
                to => to,
            };
            let spot = edit.ask(rules, hand, &mut cx.measure(), |page, from| {
                page.go(from, to)
            });
            put(edit, spot, extend);
        }
        Deed::Up | Deed::Down | Deed::PageUp | Deed::PageDown => {
            edit.history.pause();
            let caret = edit.caret(rules, hand, &mut cx.measure());
            let x = edit.goal.unwrap_or(caret.x);
            let page = (edit.port.height - caret.height).max(caret.height);
            let dy = match deed {
                Deed::Up => -caret.height,
                Deed::Down => caret.height,
                Deed::PageUp => -page,
                _ => page,
            };
            let spot = edit.ask(rules, hand, &mut cx.measure(), |page, from| {
                page.along(from, x, dy)
            });
            put(edit, spot, extend);
            edit.goal = Some(x);
        }
        Deed::Erase(to) => {
            let forward = matches!(to, To::Right | To::WordRight);
            let kind = if forward {
                Kind::Deleting
            } else {
                Kind::Erasing
            };
            if !selected.is_empty() {
                edit.replace(selected, "", Kind::Other, rules);
                return true;
            }
            let from = edit.head.index;
            let to = match to {
                To::Left | To::Right => edit.ask(rules, hand, &mut cx.measure(), |page, from| {
                    Spot::at(page.neighbor(from, forward))
                }),
                _ if rules.secret => Spot::at(if forward { edit.text.len() } else { 0 }),
                _ => edit.ask(rules, hand, &mut cx.measure(), |page, from| {
                    page.go(from, to)
                }),
            };
            let range = from.min(to.index)..from.max(to.index);
            if !range.is_empty() {
                edit.replace(range, "", kind, rules);
            }
        }
        Deed::Insert(text) => edit.insert(&text, Kind::Typing, rules),
        Deed::All => {
            edit.history.pause();
            edit.select(0, edit.text.len());
        }
        // With nothing selected, the app may have something of its own to copy.
        Deed::Cut | Deed::Copy if selected.is_empty() || rules.secret => return false,
        Deed::Copy => cx.copy(edit.text.piece(selected).into_owned()),
        Deed::Cut => {
            cx.copy(edit.text.piece(selected.clone()).into_owned());
            edit.replace(selected, "", Kind::Other, rules);
        }
        Deed::Paste => cx.paste(),
        Deed::Undo => return edit.step_back(false),
        Deed::Redo => return edit.step_back(true),
    }
    true
}

pub(super) fn put<T: Text>(edit: &mut Edit<T>, spot: Spot, extend: bool) {
    edit.head = spot;
    edit.goal = None;
    if !extend {
        edit.anchor = spot.index;
    }
}

pub(super) fn menu<T: Text>(edit: &Edit<T>, rules: Rules) -> Vec<MenuItem> {
    let nothing = edit.selected().is_empty() || rules.secret;
    let copy = MenuItem::new(COPY, "Copy").keys("Alt+C").disabled(nothing);
    let all = MenuItem::new(ALL, "Select all")
        .keys("Alt+A")
        .disabled(edit.text.len() == 0);
    if rules.fixed {
        return vec![copy, MenuItem::line(), all];
    }
    vec![
        MenuItem::new(UNDO, "Undo")
            .keys("Alt+Z")
            .enabled(edit.history.can_undo()),
        MenuItem::line(),
        MenuItem::new(CUT, "Cut").keys("Alt+X").disabled(nothing),
        copy,
        MenuItem::new(PASTE, "Paste").keys("Alt+V"),
        MenuItem::line(),
        all,
    ]
}

/// Gives a control another text, as a test does.
pub(super) fn set(
    shown: &Words,
    text: &str,
    rules: Rules,
    cx: &mut InputCx,
    tell: impl FnOnce(&str, &mut InputCx),
) {
    let edit = cx.state::<Edit>();
    edit.follow(shown, false, rules);
    let whole = 0..edit.text.len();
    if edit.text != text {
        edit.replace(whole, text, Kind::Other, rules);
        let text = edit.text.clone();
        tell(&text, cx);
    }
}
