//! What the windows about what apps may do are put together from: lists of answers, and the small window that changes one.

use super::parts;
use doma_toolkit::{
    Align, Columns, Event, Kit, List, Paint, Part, Selection, Track, Value, View, ViewCx, What,
    button, column, form, label, line, radio, radios, row, spacer, text,
};

/// A list with columns. `row` says what is in one, and what it is called.
pub fn table(
    cx: &ViewCx,
    id: &str,
    name: &str,
    columns: &Columns,
    count: usize,
    selected: Option<usize>,
    mut row: impl FnMut(usize) -> (Vec<View>, String),
) -> View {
    let list = List::new(id, count)
        .name(name)
        .columns(columns)
        .selection(&Selection::maybe(selected))
        .typing()
        .show(cx, |at| {
            let (cells, name) = row(at);
            columns
                .row(cx, cells)
                .id(format!("{id}.{at}"))
                .role(Kit::ListItem)
                .name(name)
        })
        .bar_when_needed();
    column([list.grow()])
        .align(Align::Stretch)
        .surface(Part::Sunk)
}

/// An answer in a list. A no is grey.
pub fn answer(words: &str) -> View {
    let view = text(words);
    // Not **Not isolated**, which is the opposite of a no.
    match words == "No" || words.starts_with("No, ") {
        true => view.ink(Paint::InkOff),
        false => view,
    }
}

/// Words that stand beside the first of several choices.
pub fn above(words: &str) -> View {
    text(words).align_self(Align::Start)
}

/// One choice for each answer.
pub fn choices(id: &str, name: &str, words: &[&str], chosen: usize) -> View {
    let choice = |(at, words): (usize, &&str)| radio(format!("{id}.{at}"), *words, at == chosen);
    radios(id, name, words.iter().enumerate().map(choice)).gap(4.0)
}

/// The lower edge of a small window.
pub fn foot(cx: &ViewCx, buttons: impl IntoIterator<Item = View>) -> View {
    row([spacer()].into_iter().chain(buttons))
        .gap(cx.look().size.button.between)
        .rigid()
}

/// The small window that changes one answer: what it is about, and what there is to choose from. The buttons are `<id>.ok` and
/// `<id>.cancel`, and the choices `<id>.answer.0` and so on.
pub struct Small<'a> {
    pub id: &'a str,
    /// `Address:` and `github.com`.
    pub what: Option<(&'a str, &'a str)>,
    pub app: &'a str,
    /// `May:` or `Answer:`
    pub answer: &'a str,
    pub said: Vec<&'static str>,
    pub chosen: usize,
    /// Why it can't be.
    pub problem: Option<&'a str>,
}

impl Small<'_> {
    pub fn show(self, cx: &ViewCx) -> View {
        let id = self.id;
        let what = self.what.map(|(what, value)| {
            let value = label(format!("{id}.line"), value).cut_middle();
            line(what, value)
        });
        let app = label(format!("{id}.name"), self.app).cut_middle();
        let answer = choices(
            &format!("{id}.answer"),
            self.answer.trim_end_matches(':'),
            &self.said,
            self.chosen,
        );
        let lines = what
            .into_iter()
            .chain([line("App:", app), line(above(self.answer), answer)]);
        let problem = self.problem;
        let problem = problem.map(|why| parts::warning(&format!("{id}.problem"), why));
        let buttons = foot(
            cx,
            [
                button(format!("{id}.ok"), "OK").on_return(),
                button(format!("{id}.cancel"), "Cancel").on_escape(),
            ],
        );
        column(
            [form(lines).label_width(Track::Fit)]
                .into_iter()
                .chain(problem)
                .chain([buttons]),
        )
        .gap(12.0)
        .padding(12.0)
    }
}

/// Which choice was clicked, for the ID of one of them.
pub fn chosen(id: &str, event: &Event) -> Option<usize> {
    if event.what != What::Change(Value::Bool(true)) {
        return None;
    }
    event
        .id
        .strip_prefix(id)?
        .strip_prefix(".answer.")?
        .parse()
        .ok()
}
