//! The windows. Their layout and words are those of the approved pictures in `docs/images/app-isolation`, which
//! `crates/toolkit/examples/app_permissions.rs` draws. The windows without an approved picture follow the closest one.

use crate::queue::{LEVELS, Open, ROWS, What};
use crate::sheet::{Exactly, Sheet, Tick};
use crate::words::{self, breakable};
use doma_toolkit::*;
use std::{rc::Rc, sync::Arc};

/// What is inside of the frame, in every window.
pub const WIDTH: f32 = 430.0;
/// The frame and its title beside that.
const FRAME: f32 = 8.0;
/// So high are the approved windows inside. A question with less in it is as high as the smallest one.
const QUESTION: f32 = 142.0;
const SMALL: f32 = 104.0;
const FIRST_START: f32 = 292.0;
const OPEN_IN_VM: f32 = 158.0;
/// Up to so many letters of a command or an address simply stand there. More of them scroll.
const FEW: usize = 180;
/// The first column of the first start, and each of the others.
const WHAT: f32 = 150.0;
const LEVEL: f32 = 56.0;

/// The x in the title.
pub const CLOSE: &str = "ask.close";

/// The icon of the app that asks.
#[derive(Debug, Clone)]
pub enum Icon {
    /// One of Doma's own drawings.
    Look(String),
    /// From a file that the app brought along.
    Picture(Arc<Picture>),
}

impl Default for Icon {
    fn default() -> Icon {
        Icon::Look("app".into())
    }
}

impl Icon {
    fn show(&self, size: f32) -> View {
        match self {
            Icon::Look(name) => icon(name.as_str(), size),
            Icon::Picture(picture) => image(picture.clone(), Fit::Whole)
                .width(size)
                .height(size)
                .rigid(),
        }
    }
}

/// A place above every window, in the middle of the display that is in use, with all of the keyboard. The compositor knows the
/// name: it lets nothing cover this one, and everything behind it goes dark. No window of an app can do that.
pub fn window(key: impl Into<String>) -> WindowSpec {
    let bar = Bar {
        name: "ask".into(),
        layer: Layer::Overlay,
        keyboard: BarKeyboard::Exclusive,
        ..Bar::default()
    };
    WindowSpec::bar(key, bar, Extent::FitHeight(WIDTH + FRAME))
}

/// Hears every click in a question that can't be answered yet, also on a button that is off. Somebody who clicks away in a game goes on
/// clicking when a question comes up below the pointer.
#[derive(Debug, Clone, PartialEq)]
struct Clicks;

impl Control for Clicks {
    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        let is_click = matches!(input, Input::Press { .. });
        if is_click {
            cx.tell(doma_toolkit::What::Part(0));
        }
        is_click
    }
}

/// An icon, what is asked, and buttons at the lower right, in a frame like that of a window. `doma-question` has it, too.
pub fn frame(
    title: &str,
    picture: &Icon,
    head: &str,
    body: Vec<View>,
    buttons: Vec<View>,
    height: f32,
    ready: bool,
) -> View {
    let inside = inside(picture, head, body, buttons, height, ready);
    let mut window = framed("app", title, inside).closes(CLOSE);
    if let Some(small) = window
        .children
        .first_mut()
        .and_then(|title| title.children.first_mut())
    {
        *small = picture.show(16.0);
    }
    window.sound = Some("question");
    window.name(head).role(Kit::AlertDialog)
}

/// The same without the frame, for a window that has one already.
pub fn inside(
    picture: &Icon,
    head: &str,
    body: Vec<View>,
    buttons: Vec<View>,
    height: f32,
    ready: bool,
) -> View {
    let mut words = vec![
        paragraph(breakable(head))
            .name(head)
            .id("ask.text")
            .strong(),
    ];
    words.extend(body);
    let mut inside = column([
        row([picture.show(32.0), column(words).gap(9.0).grow()])
            .gap(14.0)
            .align(Align::Start)
            .grow(),
        row(std::iter::once(View::new().grow()).chain(buttons)).gap(6.0),
    ])
    .gap(12.0)
    .padding(12.0)
    .min_height(height);
    if !ready {
        inside.control = Some(Rc::new(Clicks));
        inside = inside.id("ask.sheet");
    }
    inside
}

/// The window for a question. `ready`: its buttons can be used.
pub fn question(open: &Open, picture: &Icon, ready: bool) -> View {
    match &open.what {
        What::Question { sheet, picks, .. } => {
            let mut body = Vec::new();
            body.extend(sheet.exactly.as_ref().map(exactly));
            body.extend(
                sheet
                    .more
                    .iter()
                    .map(|more| paragraph(breakable(more)).name(more.as_str())),
            );
            if !sheet.reach.is_empty() {
                body.push(reaches(sheet, picks.reach).enabled(ready));
            }
            body.extend(sheet.boxes.iter().map(|(tick, words, _)| {
                check_box(
                    tick_id(*tick),
                    breakable(words),
                    picks.ticked.contains(tick),
                )
                .name(words.as_str())
                .enabled(ready)
            }));
            let height = if sheet.boxes.len() > 1 {
                QUESTION
            } else {
                SMALL
            };
            let buttons = sheet.buttons.iter().map(|own| {
                let view = button(format!("ask.{}", own.id), own.words.as_str()).enabled(ready);
                view.when(own.is_default, View::on_return)
            });
            frame(
                &sheet.title,
                picture,
                &sheet.head,
                body,
                buttons.collect(),
                height,
                ready,
            )
        }
        What::FirstStart(first) => {
            let app = words::app(&first.name);
            let later = format!(
                "You can change all of it later in {app}'s properties and in Control Panel."
            );
            let head = |words: &str| text(words).width(LEVEL).rigid();
            let heads = std::iter::once(text("").width(WHAT).rigid())
                .chain(LEVELS.iter().map(|(_, _, words)| head(words)));
            let rows = ROWS.iter().map(|(kind, id, what)| {
                let now = first.levels.get(kind);
                let marks = LEVELS.iter().map(|(level, level_id, words)| {
                    let mark = radio(format!("ask.{id}.{level_id}"), "", now == Some(level))
                        .name(format!("{what}: {words}"))
                        .enabled(ready);
                    row([mark]).width(LEVEL).rigid()
                });
                let marks = radios_across(format!("ask.{id}"), *what, marks).gap(0.0);
                row([text(*what).width(WHAT).rigid(), marks])
            });
            let table = column(std::iter::once(row(heads)).chain(rows)).gap(6.0);
            frame(
                &app,
                picture,
                &format!("{app} starts for the first time. What may it do?"),
                vec![table, note(breakable(&later)).name(later)],
                vec![
                    button("ask.start", "Start").on_return().enabled(ready),
                    button("ask.cancel", "Cancel").enabled(ready),
                ],
                FIRST_START,
                ready,
            )
        }
    }
}

/// **Open in VM** for a download. Its app has no name yet, so it is Explorer that asks.
pub fn open_in_vm(file: &str, internet: bool, ready: bool) -> View {
    frame(
        "Explorer",
        &Icon::Look("computer".into()),
        &format!("Open {} in a VM?", words::name(file)),
        vec![
            paragraph(
                "It runs on a small computer inside of yours, without your files. When you close it, all of it is gone.",
            ),
            check_box("vm.internet", "With internet", internet).enabled(ready),
        ],
        vec![
            button("vm.open", "Open in VM").on_return().enabled(ready),
            button("vm.without", "Open without VM").enabled(ready),
            button("vm.cancel", "Cancel").enabled(ready),
        ],
        OPEN_IN_VM,
        ready,
    )
}

pub fn tick_id(tick: Tick) -> &'static str {
    match tick {
        Tick::Change => "ask.change",
        Tick::UntilClosed => "ask.until-closed",
        Tick::Again => "ask.again",
    }
}

fn exactly(what: &Exactly) -> View {
    match what {
        Exactly::Line(line) => label("ask.exactly", line.as_str()).cut_middle(),
        Exactly::Whole(all) => whole(all),
    }
}

/// All of a command. A long one scrolls.
pub fn whole(all: &str) -> View {
    if all.chars().count() <= FEW {
        return paragraph(breakable(all)).id("ask.exactly").name(all);
    }
    let lines = Look::built_in().size.row * 5.0;
    let words = paragraph(breakable(all)).name(all).rigid();
    scroll("ask.exactly", column([words]).paddings(3.0, 6.0, 3.0, 6.0))
        .name(all)
        .bar_when_needed()
        .height(lines)
        .rigid()
        .surface(Part::Sunk)
}

fn reaches(sheet: &Sheet, on: usize) -> View {
    let choices = sheet.reach.iter().enumerate().map(|(at, reach)| {
        radio(format!("ask.reach.{at}"), breakable(&reach.words), at == on)
            .name(reach.words.as_str())
    });
    radios("ask.reach", "How far a yes goes", choices).gap(6.0)
}
