//! What Security Settings looks like: a line for each piece, and at its right when a change counts and the way to its window.

use crate::desk::Desk;
use crate::page::Cx;
use crate::pages::security::{MOST_DAYS, Piece, Security, Set};
use crate::panel;
use doma_toolkit::{
    Align, Event, Value, View, What, check_box, column, label, link, number_field, paragraph, row,
    text,
};

/// The field with the number.
pub const DAYS: &str = "settings.security.days";
/// The words below a box begin where its name does.
const INDENT: f32 = 18.0;

pub fn view(page: &Security, desk: &Desk) -> View {
    let lines = page.pieces().iter().map(|piece| line(page, piece, desk));
    column([column(lines).gap(6.0)])
}

fn line(page: &Security, piece: &Piece, desk: &Desk) -> View {
    let on = page.is_on(piece, desk);
    let name = match piece.set {
        Set::Elsewhere => text(piece.name).margins(0.0, 0.0, 0.0, INDENT),
        Set::Switch(_) | Set::Days => check_box(piece.id(), piece.name, on == Some(true))
            .enabled(on.is_some())
            .profile_key(piece.key),
    };
    let about = match piece.set {
        Set::Days => row([
            text(piece.about).soft().rigid(),
            number_field(DAYS, f64::from(page.days(desk)), 1.0..=f64::from(MOST_DAYS))
                .tells_leave()
                .name("Days")
                .profile_key(piece.key)
                .width(40.0)
                .enabled(on == Some(true)),
            text("days.").soft().rigid(),
        ])
        .gap(5.0)
        .align(Align::Center),
        Set::Switch(_) | Set::Elsewhere => paragraph(piece.about).soft(),
    };
    let counts = piece
        .counts(desk)
        .map(|words| label(format!("{}.counts", piece.id()), words).soft());
    let window = piece.opens.and_then(panel::item_of);
    let window = window.map(|item| link(format!("{}.open", piece.id()), item.name));
    // A sentence without a window beside it has all of the line.
    let beside = |view: View, end: Option<View>| {
        row([view.min_width(0.0).grow()]
            .into_iter()
            .chain(end.map(View::rigid)))
        .gap(12.0)
        .align(Align::Center)
    };
    column([
        beside(name, counts),
        beside(about, window).margins(1.0, 0.0, 0.0, INDENT),
    ])
    .rigid()
}

pub fn event(page: &mut Security, event: &Event, desk: &Desk, cx: &mut Cx<()>) {
    if event.id == DAYS {
        return match &event.what {
            What::Change(Value::Number(days)) => page.type_days(*days as u16),
            What::Submit | What::Leave => page.finish(desk, cx),
            What::Cancel => page.undo(),
            _ => {}
        };
    }
    for piece in page.pieces() {
        match &event.what {
            What::Change(Value::Bool(on)) if event.id == piece.id() => {
                page.turn(piece, *on, desk, cx);
            }
            What::Activate if event.id == format!("{}.open", piece.id()) => page.open(piece, cx),
            _ => {}
        }
    }
}
