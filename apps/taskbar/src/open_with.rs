//! The small window **Open With**: a list of programs to choose one from. Explorer asks in it about files, and Control Panel about a
//! kind of files or links.

use crate::model::apps::Icon;
use crate::pictures::Pictures;
use doma_toolkit::{
    Align, Fit, List, Part, Selection, View, ViewCx, button, buttons, column, gap, icon, image,
    item_name, paragraph, row, spacer,
};

pub const TITLE: &str = "Open With";
/// How wide the window is.
pub const WIDE: f32 = 360.0;
pub const LIST: &str = "open-with.list";
pub const SOFTWARE: &str = "open-with.software";
pub const OK: &str = "open-with.ok";
pub const CANCEL: &str = "open-with.cancel";

/// An app that can open something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    /// The name of its desktop file without the ending.
    pub id: String,
    pub name: String,
    pub icon: Icon,
}

/// The icon of an app: one of the look, or its own once that has been read.
pub fn app_icon(name: &Icon, size: f32, pictures: &Pictures) -> View {
    match name {
        Icon::Look(name) => icon(name.as_str(), size),
        Icon::File(path) => match pictures.get(path) {
            Some(picture) => image(picture, Fit::Whole).size(size, size).rigid(),
            None => icon("app", size),
        },
    }
}

/// `what` is what it is about: `notes.txt`, `3 items`. `more` stands below the list.
pub fn view(
    what: &str,
    programs: &[Program],
    chosen: Option<usize>,
    more: Option<View>,
    pictures: &Pictures,
    cx: &ViewCx,
) -> View {
    let words = format!("Choose the program you want to use to open {what}.");
    let hint = "If it isn't in the list, look for one in Software.";
    let words = column([
        paragraph(words).id("open-with.text"),
        paragraph(hint).margins(4.0, 0.0, 0.0, 0.0),
    ]);
    let list = List::new(LIST, programs.len())
        .name("Programs")
        .selection(&Selection::maybe(chosen))
        .typing()
        .show(cx, |at| {
            let program = &programs[at];
            row([
                app_icon(&program.icon, 16.0, pictures),
                item_name(program.name.as_str()).grow(),
            ])
            .gap(4.0)
            .paddings(0.0, 0.0, 0.0, 2.0)
            .id(format!("open-with.app.{}", program.id))
            .name(program.name.as_str())
        })
        .bar_when_needed()
        .first_focus();
    let list = row([list.grow()])
        .align(Align::Stretch)
        .surface(Part::Sunk)
        .height(180.0)
        .margins(12.0, 0.0, if more.is_some() { 10.0 } else { 0.0 }, 0.0);
    let head = row([icon("programs", 32.0), words.grow()])
        .gap(12.0)
        .align(Align::Start);
    let foot = buttons([
        button(SOFTWARE, "Software…"),
        spacer(),
        button(OK, "OK").on_return().disabled(chosen.is_none()),
        button(CANCEL, "Cancel").on_escape(),
    ]);
    let parts = [head, list].into_iter().chain(more);
    column(parts.chain([gap(14.0), foot])).padding(12.0)
}
