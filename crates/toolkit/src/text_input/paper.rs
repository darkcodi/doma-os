//! A text that a window is about, such as a file in Notepad. It may be as large as 100 MB.
//!
//! The text of a [`text_area`](crate::text_area) goes back and forth between the app and the control as a whole. That is simple,
//! and too slow for a large one. A [`Paper`] is shared instead: the app keeps it and shows it with [`paper`], and the control
//! changes it.

use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
    sync::Arc,
};

use accesskit::Role as Kit;
use doma_look::Family;

use super::{
    book::{Book, Rule},
    edit::{self, Edit, Rules, Text},
    history::Kind,
    paint::{self, Ground},
    seek,
    sheet::{Hand, Lines, Page, lay_out},
};
use crate::{
    app::ViewCx,
    collections::{Dropped, FILES},
    control::{Control, Cursor, Input, InputCx, MeasureCx, Refusal, Space, TextArea},
    draw::DrawCx,
    event::What,
    geometry::{Point, Rect, Size},
    look::{Look, Part, Type},
    style::{Align, Lay, Len},
    text::resized,
    view::{Scroll, View, Virtual},
};

const RULES: Rules = Rules {
    secret: false,
    fixed: false,
    lines: true,
    whole: false,
    tabs: true,
};

/// How wide the letters of the font for code are, as a part of their size.
const EVEN: f32 = 0.6;

/// What an app is told of a text is short, and so is what an input method hears.
const AROUND: usize = 1000;

/// After as many, what shows is as good as known.
const ROUNDS: usize = 6;

/// How the letters look.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Letters {
    pub style: Type,
    /// In logical pixels, if they aren't as large as the style has them.
    pub size: Option<u16>,
}

/// A text of any size, and where somebody is in it. See [`paper`].
#[derive(Debug, Default)]
pub struct Paper {
    edit: RefCell<Edit<Book>>,
    /// How it was shown last.
    hand: Cell<Option<Hand>>,
    /// The next view shows the cursor.
    reveals: Cell<bool>,
    /// How high the text was when it was laid out last.
    total: Cell<i32>,
    /// Changes with everything that shows.
    stamp: Cell<u64>,
    /// It can be read and copied, not changed.
    fixed: Cell<bool>,
}

impl Text for Book {
    fn len(&self) -> usize {
        self.len()
    }

    fn piece(&self, range: Range<usize>) -> Cow<'_, str> {
        Cow::Owned(self.slice(range))
    }

    fn change(&mut self, range: Range<usize>, with: &str) {
        self.replace(range, with);
    }

    fn fit(&self, index: usize) -> usize {
        self.fit(index)
    }

    fn with_lines<R>(
        edit: &mut Edit<Book>,
        rules: Rules,
        hand: Hand,
        cx: &mut MeasureCx,
        ask: impl FnOnce(&dyn Lines, &mut MeasureCx) -> R,
    ) -> R {
        let page = edit.port.height;
        if edit.preedit.is_some() {
            let mut shown = with_preedit(edit);
            settle_around(&mut shown, edit.caret_spot(rules).index, page, hand, cx);
            return ask(&shown, cx);
        }
        settle_around(&mut edit.text, edit.head.index, page, hand, cx);
        ask(&edit.text, cx)
    }
}

/// The text with what an input method has so far. It costs little, because all but one chunk is shared.
fn with_preedit(edit: &Edit<Book>) -> Book {
    let mut shown = edit.text.clone();
    if let Some((preedit, _)) = &edit.preedit {
        shown.replace(edit.head.index..edit.head.index, preedit);
    }
    shown
}

/// Lays out what is this far above and below a place, so that heights there are no guesses.
fn settle_around(book: &mut Book, index: usize, far: i32, hand: Hand, cx: &mut MeasureCx) {
    let at = book.line_of(index);
    // Lines that are lower than the guess leave room for others.
    for _ in 0..ROUNDS {
        let (line, before) = (book.line(at), book.height());
        settle(book, line.top - far..line.top + line.height + far, hand, cx);
        if book.height() == before {
            break;
        }
    }
}

/// Lays out what is between these heights. Gives back the width of the widest line there, if lines aren't wrapped.
fn settle(book: &mut Book, part: Range<i32>, hand: Hand, cx: &mut MeasureCx) -> i32 {
    let row = row_of(hand, cx);
    let mut widest = 0;
    let first = book.line_at(part.start);
    let from = book.line(first).top;
    // What is above the part stays where it is, even if a line at its beginning gets higher.
    let mut top = from;
    for at in first..book.count() {
        if top >= part.end {
            break;
        }
        let known = book.known_rows(at).filter(|_| hand.wrap.is_some());
        let rows = known.unwrap_or_else(|| {
            let size = lay_out(book.words(at), hand, Vec::new(), cx).size();
            widest = widest.max(size.width);
            ((size.height + row / 2) / row).max(1) as u32
        });
        if known.is_none() && hand.wrap.is_some() {
            book.know(at, rows);
        }
        top += rows as i32 * row;
    }
    widest
}

fn row_of(hand: Hand, cx: &MeasureCx) -> i32 {
    let style = resized(cx.look.text(hand.style), hand.letters);
    ((style.line * cx.scale()).round() as i32).max(1)
}

/// Where a view of the text is, in pixels.
struct Laid {
    at: Point,
    /// Only if the view has to go there.
    across: Option<i32>,
    size: Size,
    /// The part with nothing left to guess.
    known: Range<i32>,
}

impl Paper {
    /// What the app hears as [`What::Custom`] after a change of the text.
    pub const CHANGED: &str = "text";
    /// The same if only the cursor or the selection moved.
    pub const MOVED: &str = "place";

    pub fn new(text: &str) -> Paper {
        Paper::of(Prepared::new(text))
    }

    /// A text that was made ready on another thread.
    pub fn of(prepared: Prepared) -> Paper {
        let own = Paper::default();
        own.edit.borrow_mut().text = prepared.0;
        own
    }

    /// Another text takes the place of this one, as when a file is read again. The cursor stays where it is, as far as it can,
    /// and there is nothing to undo.
    pub fn set(&self, prepared: Prepared) {
        let mut edit = self.edit.borrow_mut();
        let (number, start) = edit.text.line_number(edit.head.index);
        let column = edit.head.index - start;
        edit.text = prepared.0;
        edit.preedit = None;
        edit.history.forget();
        edit.version += 1;
        let start = edit.text.line_start(number);
        let end = start + edit.text.words(edit.text.line_of(start)).len();
        let index = edit.fit((start + column).min(end));
        edit.select(index, index);
        drop(edit);
        self.changed(true);
    }

    /// From now on, it can only be read and copied, or changed again.
    pub fn fix(&self, fixed: bool) {
        self.fixed.set(fixed);
        self.changed(false);
    }

    fn rules(&self) -> Rules {
        Rules {
            fixed: self.fixed.get(),
            ..RULES
        }
    }

    fn changed(&self, reveals: bool) {
        self.stamp.set(self.stamp.get() + 1);
        self.reveals.set(self.reveals.get() || reveals);
    }

    /// The same number means the same text: another one after a change, and the old one after `undo`.
    pub fn state(&self) -> u64 {
        self.edit.borrow().history.state()
    }

    /// In bytes.
    pub fn len(&self) -> usize {
        self.edit.borrow().text.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The text as it is now, in parts, for another thread that writes it somewhere. It costs nothing.
    pub fn parts(&self) -> Vec<Arc<str>> {
        self.edit.borrow().text.parts()
    }

    /// How many lines it has, as people count them.
    pub fn lines(&self) -> usize {
        self.edit.borrow().text.breaks() + 1
    }

    /// The line and the column of the cursor, counted from 1.
    pub fn place(&self) -> (usize, usize) {
        let edit = self.edit.borrow();
        let (line, start) = edit.text.line_number(edit.head.index);
        let before = edit.text.slice(start..edit.head.index);
        (line + 1, before.chars().count() + 1)
    }

    /// In bytes. Empty where only the cursor is.
    pub fn selected(&self) -> Range<usize> {
        self.edit.borrow().selected()
    }

    pub fn selected_text(&self) -> String {
        let edit = self.edit.borrow();
        edit.text.slice(edit.selected())
    }

    /// Selects a part, and shows it.
    pub fn select(&self, range: Range<usize>) {
        let mut edit = self.edit.borrow_mut();
        edit.finish(RULES);
        let (from, to) = (edit.fit(range.start), edit.fit(range.end));
        edit.history.pause();
        edit.select(from, to);
        drop(edit);
        self.changed(true);
    }

    pub fn select_all(&self) {
        let mut edit = self.edit.borrow_mut();
        edit.finish(RULES);
        edit.history.pause();
        let end = edit.text.len();
        edit.select(0, end);
        drop(edit);
        self.changed(false);
    }

    /// The cursor goes to the beginning of a line, counted from 1.
    pub fn go_to_line(&self, number: usize) {
        let start = self.edit.borrow().text.line_start(number.saturating_sub(1));
        self.select(start..start);
    }

    /// Types over what is selected.
    pub fn insert(&self, text: &str) {
        if self.fixed.get() {
            return;
        }
        let mut edit = self.edit.borrow_mut();
        edit.finish(RULES);
        if text.is_empty() {
            let selected = edit.selected();
            if !selected.is_empty() {
                edit.replace(selected, "", Kind::Other, RULES);
            }
        } else {
            edit.insert(text, Kind::Other, RULES);
        }
        drop(edit);
        self.changed(true);
    }

    pub fn can_undo(&self) -> bool {
        self.edit.borrow().history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.edit.borrow().history.can_redo()
    }

    pub fn undo(&self) {
        self.step(false);
    }

    pub fn redo(&self) {
        self.step(true);
    }

    fn step(&self, redo: bool) {
        if self.fixed.get() {
            return;
        }
        let mut edit = self.edit.borrow_mut();
        edit.finish(RULES);
        edit.step_back(redo);
        drop(edit);
        self.changed(true);
    }

    /// Selects the next place after the selection where this is written, or the one before it, and goes on at the other end of the
    /// text. False if it is nowhere.
    pub fn find(&self, what: &str, case: bool, forward: bool) -> bool {
        let found = {
            let edit = self.edit.borrow();
            let (selected, end) = (edit.selected(), edit.text.len());
            let parts = edit.text.parts();
            let look = |range| seek::seek(&parts, what, case, range, forward);
            if forward {
                look(selected.end..end).or_else(|| look(0..end))
            } else {
                look(0..selected.start).or_else(|| look(0..end))
            }
        };
        let is_there = found.is_some();
        if let Some(found) = found {
            self.select(found);
        }
        is_there
    }

    /// Whether what is selected is this.
    pub fn has_selected(&self, what: &str, case: bool) -> bool {
        let selected = self.selected();
        // No letter becomes longer than three of them.
        selected.len() <= what.len() * 3 && seek::is(&self.selected_text(), what, case)
    }

    /// Puts something else in all places where this is written, as one step to undo. Says how many there were.
    pub fn replace_all(&self, what: &str, with: &str, case: bool) -> usize {
        if self.fixed.get() {
            return 0;
        }
        let mut edit = self.edit.borrow_mut();
        edit.finish(RULES);
        let (parts, end) = (edit.text.parts(), edit.text.len());
        let mut places = Vec::new();
        let mut from = 0;
        while let Some(found) = seek::seek(&parts, what, case, from..end, true) {
            from = found.end;
            places.push(found);
        }
        let (Some(first), Some(last)) = (places.first(), places.last()) else {
            return 0;
        };
        let whole = first.start..last.end;
        let old = edit.text.slice(whole.clone());
        let mut new = String::with_capacity(old.len());
        let mut at = whole.start;
        for place in &places {
            new.push_str(&old[at - whole.start..place.start - whole.start]);
            new.push_str(with);
            at = place.end;
        }
        edit.replace(whole, &new, Kind::Other, RULES);
        edit.history.pause();
        drop(edit);
        self.changed(true);
        places.len()
    }

    /// Gets everything ready that shows from here, and says where that is.
    fn lay(&self, letters: Letters, wrap: bool, at: Point, port: Size, cx: &mut MeasureCx) -> Laid {
        let edit = &mut *self.edit.borrow_mut();
        let (side, above) = room(cx.look, cx.scale());
        let width = (port.width - side * 2).max(1);
        let hand = Hand {
            style: letters.style,
            letters: letters.size,
            wrap: wrap.then_some(width),
            diff: false,
        };
        let style = resized(cx.look.text(hand.style), hand.letters);
        let row = row_of(hand, cx);
        let rule = Rule {
            wrap: hand.wrap,
            size: style.size * cx.scale(),
            even: (style.family == Family::Mono).then_some(EVEN),
            row,
        };
        let mut y = at.y - above;
        let mut across = None;
        // The line at the top stays there, whatever else becomes higher.
        let top = edit.text.line_at(y);
        let into = y - edit.text.line(top).top;
        let start = edit.text.line(top).range.start;
        let before = self.hand.replace(Some(hand));
        edit.text.follow(rule);
        if before != Some(hand) {
            // Other rows: the same words stay at the top.
            y = edit.text.line(edit.text.line_of(start)).top + into.min(0);
        }
        if self.reveals.take() {
            edit.port.height = port.height;
            let caret = edit.caret(RULES, hand, cx);
            if caret.y < y || caret.bottom() > y + port.height - above * 2 {
                // With what is around it.
                y = caret.y - port.height / 3;
            }
            let left = at.x + side;
            if hand.wrap.is_none() && !(at.x..at.x + width).contains(&caret.x) {
                across = Some((caret.x + side - width / 2).max(0));
            } else if hand.wrap.is_none() && caret.x < left {
                across = Some(0);
            }
        }
        let top = edit.text.line_at(y);
        let into = y - edit.text.line(top).top;
        let mut widest = 0;
        for _ in 0..ROUNDS {
            let before = edit.text.height();
            let part = y - port.height..y + port.height * 2;
            widest = settle(&mut edit.text, part, hand, cx).max(widest);
            y = edit.text.line(top).top + into;
            if edit.text.height() == before {
                break;
            }
        }
        let shown = if edit.preedit.is_some() {
            with_preedit(edit).height()
        } else {
            edit.text.height()
        };
        self.total.set(shown);
        let height = shown + above * 2;
        let at = Point::new(at.x, (y + above).min(height - port.height).max(0));
        let wide = match hand.wrap {
            Some(_) => 0,
            // With room for a cursor behind the last letter.
            None => edit.text.widest().max(widest) + side * 2 + cx.px(2.0),
        };
        Laid {
            at,
            across,
            size: Size::new(wide, height),
            known: (at.y - port.height / 2).max(0)..at.y + port.height + port.height / 2,
        }
    }
}

/// A text that is ready to be shown. Making it takes a moment for a large one, so it can be made on another thread.
#[derive(Debug, Default)]
pub struct Prepared(Book);

impl Prepared {
    pub fn new(text: &str) -> Prepared {
        Prepared(Book::new(text))
    }

    /// Whether a text has more lines than there is room for on a screen: 20 million.
    pub fn is_too_long(text: &str) -> bool {
        Book::is_too_long(text)
    }
}

/// Between the edge and the text, sideways and above.
fn room(look: &Look, scale: f32) -> (i32, i32) {
    let px = |logical| crate::control::px(logical, scale);
    (px(look.size.field.padding), px(2.0))
}

/// Shows a [`Paper`], to write on. It fills the room it gets and scrolls. `Tab` is a letter here, as everywhere else.
#[track_caller]
pub fn paper(
    id: impl Into<String>,
    own: &Rc<Paper>,
    letters: Letters,
    wrap: bool,
    cx: &ViewCx,
) -> View {
    let id = id.into();
    let width = cx.visible_width(&id);
    let (at, port) = cx.scroll_place(&id).unwrap_or((
        Point::default(),
        Size::new(width, cx.px(cx.window_size().1)),
    ));
    let laid = cx.measure(|cx| own.lay(letters, wrap, at, Size::new(width, port.height), cx));
    cx.knows_part(&id, laid.known.clone());
    let sheet = PaperSheet {
        paper: own.clone(),
        stamp: own.stamp.get(),
        letters,
        wrap,
    };
    let mut inside = View::new();
    inside.control = Some(Rc::new(Wide(laid.size.width)));
    let edit = own.edit.borrow();
    let some = edit.text.slice(0..edit.fit(20 * AROUND));
    let mut view = View::of(id, Kit::MultilineTextInput, sheet)
        .value(some)
        .surface(Part::Sunk)
        .grow();
    view.children = vec![inside];
    view.scroll = Some(Scroll {
        across: !wrap,
        down: true,
        part: Some(Virtual {
            start: 0,
            total: laid.size.height,
        }),
        // Only then: a key may have scrolled since the last layout, and that counts.
        to: (laid.at.y != at.y).then_some(laid.at.y),
        to_across: laid.across,
        ..Scroll::default()
    });
    view
}

/// As wide as the longest line, so that the area around it knows how far it can scroll.
#[derive(Debug, PartialEq)]
struct Wide(i32);

impl Control for Wide {
    fn lay(&self, _: &View, _: &Look) -> Lay {
        Lay {
            align_self: Some(Align::Start),
            ..Lay::default()
        }
    }

    fn measure(&self, _: &View, _: Space, _: &mut MeasureCx) -> Size {
        // What has no height doesn't count.
        Size::new(self.0, 1)
    }
}

#[derive(Debug)]
struct PaperSheet {
    paper: Rc<Paper>,
    stamp: u64,
    letters: Letters,
    wrap: bool,
}

impl PartialEq for PaperSheet {
    fn eq(&self, other: &PaperSheet) -> bool {
        Rc::ptr_eq(&self.paper, &other.paper)
            && (self.stamp, self.letters, self.wrap) == (other.stamp, other.letters, other.wrap)
    }
}

impl Control for PaperSheet {
    fn lay(&self, _: &View, _: &Look) -> Lay {
        Lay {
            min_width: Some(Len::Px(0.0)),
            min_height: Some(Len::Px(0.0)),
            ..Lay::default()
        }
    }

    fn draw_over(&self, cx: &mut DrawCx) {
        let (Some(scrolled), Some(hand)) = (cx.scrolled, self.paper.hand.get()) else {
            return;
        };
        let port = scrolled.port;
        let (side, above) = room(cx.look, cx.scale());
        let edit = &mut *self.paper.edit.borrow_mut();
        let corner = cx.rect().origin();
        edit.origin = Point::new(
            port.x + side - scrolled.at.x - corner.x,
            port.y + above - scrolled.at.y - corner.y,
        );
        edit.port = port.translate(-corner.x, -corner.y);
        let ground = Ground {
            selected: edit.selected_shown(RULES),
            unfinished: edit.unfinished(RULES),
            origin: edit.origin,
            hint: "",
            invalid: false,
            ink: None,
            port,
            rules: self.paper.rules(),
            hand,
            width: 0,
            diff: None,
        };
        let spot = edit.caret_spot(RULES);
        let preedit = edit.preedit.is_some().then(|| with_preedit(edit));
        let book = preedit.as_ref().unwrap_or(&edit.text);
        // Nobody needs the cursor while it is out of sight, and its line may be long.
        let line = book.line(book.line_of(spot.index));
        let from = scrolled.at.y - above;
        let shows = line.top < from + port.height && line.top + line.height > from;
        let caret = if shows {
            Page {
                lines: book,
                hand,
                cx: &mut cx.measure(),
            }
            .caret(spot)
        } else {
            Rect::default()
        };
        paint::text(book, caret, ground, cx);
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        // Beside the text is its scroll bar.
        if let Input::Press { at, .. } = input
            && cx.in_content(*at).is_none()
        {
            return false;
        }
        let Some(hand) = self.paper.hand.get() else {
            return false;
        };
        // A file that is dropped here is for the app.
        match input {
            Input::DragOver { kinds, .. } if kinds.iter().any(|kind| kind == FILES) => {
                cx.accept(FILES);
                return true;
            }
            Input::Drop {
                kind, data, copy, ..
            } if kind == FILES => {
                cx.tell(What::Drop(Dropped {
                    kind: kind.clone(),
                    data: data.clone(),
                    row: None,
                    group: None,
                    at: (0.0, 0.0),
                    copy: *copy,
                }));
                return true;
            }
            _ => {}
        }
        let edit = &mut *self.paper.edit.borrow_mut();
        let state = |edit: &Edit<Book>| (edit.version, edit.anchor, edit.head);
        let before = state(edit);
        let taken = edit::handle(edit, self.paper.rules(), hand, None, input, cx);
        let after = state(edit);
        if before != after {
            self.paper.changed(false);
            let news = if before.0 == after.0 {
                Paper::MOVED
            } else {
                Paper::CHANGED
            };
            cx.tell(What::Custom(news.into()));
        }
        if taken && cx.is_focused() && !matches!(input, Input::Blur) {
            self.follow_caret(edit, hand, input, cx);
        }
        taken
    }

    fn focusable(&self) -> bool {
        true
    }

    fn cursor(&self) -> Cursor {
        Cursor::Text
    }

    fn actions(&self) -> &'static [&'static str] {
        &["set-value"]
    }

    fn act(&self, action: &str, value: Option<&str>, cx: &mut InputCx) -> Result<(), Refusal> {
        if action != "set-value" {
            return Err(Refusal::unsupported(action));
        }
        self.paper.select_all();
        self.paper.insert(value.unwrap_or_default());
        cx.tell(What::Custom(Paper::CHANGED.into()));
        Ok(())
    }
}

impl PaperSheet {
    /// Scrolls to the cursor after typing, and tells the input method about it.
    fn follow_caret(&self, edit: &mut Edit<Book>, hand: Hand, input: &Input, cx: &mut InputCx) {
        let moves = matches!(
            input,
            Input::Key(_) | Input::Paste(_) | Input::Commit { .. } | Input::Preedit { .. }
        );
        let caret = edit.caret(RULES, hand, &mut cx.measure());
        let place = caret.translate(edit.origin.x, edit.origin.y);
        if moves || edit.is_dragging() {
            super::keep_in_view(edit.port, place, RULES, cx);
            if caret.bottom() > self.paper.total.get() {
                // The window can't scroll that far yet. The next view does it.
                self.paper.reveals.set(true);
            }
        }
        let at = edit.head.index;
        let line = edit.text.line(edit.text.line_of(at)).range;
        let from = edit.fit(at.saturating_sub(AROUND).max(line.start));
        let to = edit.fit((at + AROUND).min(line.end).max(at));
        cx.text_area(Some(TextArea {
            cursor: place,
            around: edit.text.slice(from..to),
            at: at - from,
            password: false,
        }));
    }
}
