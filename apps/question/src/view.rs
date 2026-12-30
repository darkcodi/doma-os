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

/// The x in the title.
pub use doma_ask::view::CLOSE;

/// `ready`: its buttons can be used.
pub fn sheet(sheet: &Sheet, chosen: usize, ready: bool) -> View {
    let mut body: Vec<View> = sheet
        .body
        .iter()
        .enumerate()
        .map(|(at, own)| part(own).id(format!("question.part.{at}")))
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
        body.push(choices.enabled(ready));
    }
    let buttons = sheet.buttons.iter().map(|own| {
        button(format!("question.{}", own.id), own.words.as_str())
            .enabled(ready)
            .when(own.is_default, View::on_return)
    });
    ask::frame(
        &sheet.title,
        &Icon::Look(sheet.icon.clone()),
        &sheet.head,
        body,
        buttons.collect(),
        HEIGHT,
        ready,
    )
}

fn part(part: &Part) -> View {
    let words = |words: &str| paragraph(breakable(words)).name(words);
    match part {
        Part::Text(text) => words(text),
        Part::Exactly(text) => ask::whole(text),
        Part::Facts(facts) => {
            let cells = facts
                .iter()
                .flat_map(|(what, is)| [text(what.as_str()).align_self(Align::Start), words(is)]);
            let view = grid([Track::Fit, Track::Share(1.0, 0.0.into())], cells);
            few(view.gap(12.0).line_gap(5.0), facts.len())
        }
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
