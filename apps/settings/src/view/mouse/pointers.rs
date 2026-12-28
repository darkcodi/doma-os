//! The tab Pointers: how large they are, all of them, and whether `Ctrl` shows where the pointer is.

use super::switch;
use crate::desk::Desk;
use crate::page::Cx;
use crate::pages::mouse::{Mouse, Msg};
use crate::view::parts::words;
use doma_pointers::CursorIcon;
use doma_profile::PointerSize;
use doma_toolkit::{
    Align, Control, DrawCx, Event, Justify, List, Part, Picture, Rect, Selection, Value, View,
    ViewCx, What, column, group, radio, radios, row, text,
};
use std::rc::Rc;
use std::sync::Arc;

const SIZE: &str = "settings.mouse.pointer-size";
const LIST: &str = "settings.mouse.pointers";

/// All that Doma has, those that people see every day first.
const ALL: [(&str, CursorIcon); 17] = [
    ("Choose", CursorIcon::Default),
    ("Link", CursorIcon::Pointer),
    ("Text", CursorIcon::Text),
    ("Busy", CursorIcon::Wait),
    ("Working, go on", CursorIcon::Progress),
    ("Not possible", CursorIcon::NotAllowed),
    ("Help", CursorIcon::Help),
    ("Move", CursorIcon::Move),
    ("Take along", CursorIcon::Grab),
    ("Taken along", CursorIcon::Grabbing),
    ("Copy", CursorIcon::Copy),
    ("Make a link", CursorIcon::Alias),
    ("Exact place", CursorIcon::Crosshair),
    ("Wider or narrower", CursorIcon::EwResize),
    ("Higher or lower", CursorIcon::NsResize),
    (
        "Larger or smaller, to the lower right",
        CursorIcon::NwseResize,
    ),
    (
        "Larger or smaller, to the lower left",
        CursorIcon::NeswResize,
    ),
];

/// A pointer as the desktop draws it on this display.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Drawn {
    icon: CursorIcon,
    factor: f64,
}

/// The picture, as long as it stays the same.
#[derive(Default)]
struct Kept(Option<(Drawn, Arc<Picture>)>);

impl Control for Drawn {
    fn draw(&self, cx: &mut DrawCx) {
        let place = cx.rect();
        let kept = cx.state::<Kept>().0.take();
        let kept = kept.filter(|(drawn, _)| drawn == self);
        let picture = kept.map(|(_, picture)| picture).unwrap_or_else(|| {
            let (width, height, pixels) = doma_pointers::of(self.icon).pixels(self.factor);
            let pixels = pixels.into_iter();
            Arc::new(Picture {
                width: width as u32,
                height: height as u32,
                pixels: pixels
                    .map(|(white, opaque)| [white, white, white, opaque])
                    .collect(),
            })
        });
        cx.state::<Kept>().0 = Some((*self, picture.clone()));
        let (width, height) = (picture.width as i32, picture.height as i32);
        // Never larger or smaller than it is, so that it stays sharp.
        cx.picture(picture, Rect::new(place.x, place.y, width, height));
    }
}

/// How often this size has the pixels of the drawing on this display.
fn factor(size: PointerSize, cx: &ViewCx) -> f64 {
    doma_pointers::factor(f64::from(size.pixels()) * f64::from(cx.scale()))
}

/// Its name is beside it.
fn drawn(icon: CursorIcon, size: PointerSize, cx: &ViewCx) -> View {
    let factor = factor(size, cx);
    let (width, height) = doma_pointers::of(icon).size();
    let logical = |pixels: usize| ((pixels as f64 * factor).ceil() / f64::from(cx.scale())) as f32;
    View {
        control: Some(Rc::new(Drawn { icon, factor })),
        ..View::new()
    }
    .size(logical(width), logical(height))
    .rigid()
}

/// In the middle of a box that is as wide and high as this.
fn centered(inside: View, width: f32) -> View {
    row([inside])
        .align(Align::Center)
        .justify(Justify::Center)
        .width(width)
        .rigid()
}

pub fn view(page: &Mouse, desk: &Desk, cx: &ViewCx) -> View {
    let mouse = desk.setup().map(|setup| setup.mouse);
    let size = mouse.map(|mouse| mouse.pointer_size);
    let now = size.unwrap_or_default();
    let choices = PointerSize::ALL.into_iter().enumerate().map(|(at, one)| {
        radio(format!("{SIZE}.{at}"), one.title(), size == Some(one)).enabled(size.is_some())
    });
    let (_, chosen) = ALL[page.pointer.min(ALL.len() - 1)];
    let preview = centered(drawn(chosen, now, cx), 78.0).surface(Part::Sunk);
    let head = row([
        group(
            "settings.mouse.sizes",
            "Size",
            [radios(SIZE, "Size", choices).gap(4.0)],
        )
        .grow(),
        preview,
    ])
    .gap(12.0)
    .align(Align::Stretch);

    // The highest one is the hourglass, with 22 pixels.
    let high = (22.0 * factor(now, cx)).ceil() / f64::from(cx.scale());
    let list = List::new(LIST, ALL.len())
        .name("Pointers")
        .selection(&Selection::maybe(Some(page.pointer)))
        .row_height(high as f32 + 12.0)
        .show(cx, |at| {
            let (name, icon) = ALL[at];
            row([text(name).grow(), centered(drawn(icon, now, cx), 84.0)])
                .paddings(0.0, 6.0, 0.0, 6.0)
                .id(format!("settings.mouse.pointer.{at}"))
                .name(name)
        })
        .surface(Part::Sunk)
        .grow();
    column([
        head,
        list,
        switch(
            "ctrl",
            "Show where the pointer is when I press Ctrl twice",
            mouse.map(|mouse| mouse.ctrl_shows_pointer),
        ),
        words(
            "settings.mouse.follow",
            "Some apps have the new size only after they are started again.",
        )
        .soft(),
    ])
}

/// Returns whether it was for this tab.
pub fn event(page: &mut Mouse, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) -> bool {
    match (event.id.as_str(), &event.what) {
        (LIST, What::Select(chosen)) => {
            if let Some(at) = chosen.lead {
                page.pointer = at;
            }
        }
        (id, What::Change(Value::Bool(_))) if id.starts_with(SIZE) => {
            let at = id.rsplit_once('.').and_then(|(_, at)| at.parse().ok());
            let size = at.and_then(|at: usize| PointerSize::ALL.get(at));
            if let Some(size) = size {
                page.set("mouse.pointer-size", size, desk, cx);
            }
        }
        _ => return false,
    }
    true
}
