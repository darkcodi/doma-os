//! Draws a sheet, in the frame of the question what an app may do. Its layout is that of the approved pictures in
//! `docs/images/security-options`.

use crate::sheet::{Part, Sheet};
use doma_ask::view::{self as ask, Icon};
use doma_ask::words::breakable;
use doma_toolkit::*;

/// A window is at least so high inside.
const HEIGHT: f32 = 104.0;
/// So many lines of a table or of facts show. More of them scroll.
const LINES: usize = 10;
/// And of a file.
const FILE: usize = 12;

/// So many rows of a list show.
const ROWS: usize = 6;

/// The x in the title.
pub use doma_ask::view::CLOSE;

/// The list, if there is one.
pub const LIST: &str = "question.list";

/// `picture` is beside the bold sentence, and `below` stands under the choices. `ready`: its buttons can be used. `beside`: it is in an ordinary window, which has a frame.
pub fn sheet(
    sheet: &Sheet,
    picture: &Icon,
    below: &[Part],
    chosen: usize,
    ready: bool,
    beside: bool,
    cx: &ViewCx,
) -> View {
    let mut body: Vec<View> = sheet
        .body
        .iter()
        .enumerate()
        .map(|(at, own)| match own {
            Part::List { name, heads, rows } => list(name, heads, rows, chosen, cx).enabled(ready),
            _ => part(own).id(format!("question.part.{at}")),
        })
        .collect();
    if !sheet.choices.is_empty() {
        let choices = sheet.choices.iter().enumerate().map(|(at, words)| {
            radio(
                format!("question.choice.{at}"),
                breakable(words),
                at == chosen,
            )
            .name(words.as_str())
        });
        let choices = radios("question.choice", "How far a yes goes", choices).gap(6.0);
        let choices = choices.enabled(ready);
        body.push(match sheet.note.as_str() {
            "" => choices,
            // Below the words, and not below the circle.
            note => column([
                choices,
                paragraph(breakable(note))
                    .name(note)
                    .soft()
                    .margins(0.0, 0.0, 0.0, 18.0)
                    .id("question.note"),
            ])
            .gap(4.0),
        });
    }
    let mut before = 0;
    body.extend(below.iter().enumerate().map(|(at, own)| match own {
        Part::Boxes { head, boxes } => {
            let first = before;
            before += boxes.len();
            ticks(head, boxes, first).enabled(ready)
        }
        _ => part(own).id(format!("question.below.{at}")),
    }));
    let buttons = sheet.buttons.iter().map(|own| {
        button(format!("question.{}", own.id), own.words.as_str())
            .enabled(ready)
            .when(own.is_default, View::on_return)
    });
    let buttons = buttons.collect();
    match beside {
        true => ask::inside(picture, &sheet.head, body, buttons, HEIGHT, ready),
        false => ask::frame(
            &sheet.title,
            picture,
            &sheet.head,
            body,
            buttons,
            HEIGHT,
            ready,
        ),
    }
}

/// `first` is the number of the first box.
fn ticks(head: &str, boxes: &[(String, bool)], first: usize) -> View {
    let all = boxes.iter().enumerate().map(|(at, (words, on))| {
        let id = format!("question.box.{}", first + at);
        check_box(id, breakable(words), *on).name(words.as_str())
    });
    let all = few(column(all).gap(5.0), boxes.len());
    match head {
        "" => all,
        head => column([paragraph(head), all]).gap(6.0),
    }
}

/// As high as its rows, but at most [`ROWS`] of them. Then it scrolls.
fn list(name: &str, heads: &[String; 2], rows: &[[String; 2]], chosen: usize, cx: &ViewCx) -> View {
    let [first, second] = heads;
    let columns = Columns::new([
        Column::new("first", first.as_str(), 150.0).unsorted(),
        Column::growing("second", second.as_str(), 100.0).unsorted(),
    ])
    .fit(cx, LIST);
    let size = &cx.look().size;
    let shown = rows.len().clamp(2, ROWS) as f32;
    let list = List::new(LIST, rows.len())
        .name(name)
        .columns(&columns)
        .selection(&Selection::one(chosen))
        .show(cx, |at| {
            let cells = rows[at]
                .each_ref()
                .map(|cell| text(breakable(cell)).cut_middle());
            columns
                .row(cx, cells)
                .id(format!("{LIST}.{at}"))
                .name(rows[at][0].as_str())
                .value(rows[at][1].as_str())
        })
        .bar_when_needed();
    row([list])
        .align(Align::Stretch)
        .surface(doma_toolkit::Part::Sunk)
        .height((shown + 1.0) * size.row + 6.0)
        .rigid()
}

fn part(part: &Part) -> View {
    let words = |words: &str| paragraph(breakable(words)).name(words);
    match part {
        Part::Text(text) => words(text),
        Part::Exactly(text) => ask::whole(text),
        Part::File(text) => {
            let height = Look::built_in().size.row * FILE as f32;
            let inside = column([words(text).rigid()]).paddings(3.0, 6.0, 3.0, 6.0);
            scroll("question.file", inside)
                .name(text.as_str())
                .bar_when_needed()
                .height(height)
                .rigid()
                .surface(doma_toolkit::Part::Sunk)
        }
        Part::Facts(facts) => {
            let cells = facts
                .iter()
                .flat_map(|(what, is)| [text(what.as_str()).align_self(Align::Start), words(is)]);
            let view = grid([Track::Fit, Track::Share(1.0, 0.0.into())], cells);
            few(view.gap(12.0).line_gap(5.0), facts.len())
        }
        // [`sheet`] draws these.
        Part::List { .. } | Part::Boxes { .. } => View::new(),
        Part::Table { heads, rows } => {
            let heads = heads
                .iter()
                .map(|head| text(head.as_str()).soft().text(Type::Note));
            let cells = rows.iter().flatten().map(|cell| words(cell));
            let columns = [Track::Fit, Track::Share(1.0, 0.0.into())];
            let view = grid(columns, heads.chain(cells));
            few(view.gap(32.0).line_gap(5.0), rows.len())
        }
    }
}

/// The buttons have to stay on the screen.
fn few(view: View, lines: usize) -> View {
    if lines <= LINES {
        return view;
    }
    let height = Look::built_in().size.row * LINES as f32;
    let inside = column([view.rigid()]).paddings(3.0, 6.0, 3.0, 6.0);
    scroll("question.scroll", inside)
        .bar_when_needed()
        .height(height)
        .rigid()
        .surface(doma_toolkit::Part::Sunk)
}
