//! **Add Printer**: what is switched on, or an address, and then a name for it. It never asks for a port or a maker.

use crate::app::{Page, Wizard};
use doma_printing::words;
use doma_toolkit::*;

pub const WINDOW: &str = "printers.add";
pub const LIST: &str = "add.found";

pub fn spec(parent: &str) -> WindowSpec {
    let [width, height] = Look::built_in().size.open.add_printer;
    let mut spec = WindowSpec::dialog(WINDOW, "Add Printer", parent, width).icon("print");
    spec.size = Extent::Fixed(width, height);
    spec
}

pub fn view(add: &Wizard, cx: &ViewCx) -> View {
    let is_free = add.asks.is_none();
    let foot = |back: bool, next: &str, can: bool| wizard_buttons("add", back, next, can);
    match add.page {
        Page::Which => wizard(
            banner(
                "print",
                "Which printer?",
                "These are switched on, in your network or plugged in.",
            ),
            which(add, cx),
            foot(false, "Next >", is_free && chosen(add).is_some()),
        ),
        Page::Address => wizard(
            banner(
                "print",
                "Where is the printer?",
                "Its address is in its menu, or on a page that it prints.",
            ),
            address(add),
            foot(true, "Next >", is_free && !add.typed.trim().is_empty()),
        ),
        Page::Driver => {
            let [back, _, cancel] = foot(true, "Next >", false);
            wizard(
                banner(
                    "print",
                    "This printer needs a driver",
                    "Newer ones print without one.",
                ),
                driver(add),
                [back, cancel],
            )
        }
        Page::Ready => wizard_cover(ready(add), foot(true, "Finish", true)),
    }
}

/// The row that is selected. The printer may be switched off again.
fn chosen(add: &Wizard) -> Option<usize> {
    let mut found = add.found.iter();
    found.position(|found| Some(&found.address) == add.chosen.as_ref())
}

/// What it does right now, or what went wrong.
fn says(add: &Wizard, otherwise: &str) -> View {
    let line = label(
        "add.says",
        match (&add.asks, add.trouble) {
            (Some(name), _) => format!("Asking “{name}” what it can do…"),
            (None, Some(trouble)) => words::trouble(trouble).to_owned(),
            (None, None) => otherwise.to_owned(),
        },
    );
    match (&add.asks, add.trouble) {
        (None, Some(_)) => line.wrapped().ink(Paint::Warn),
        _ => line.wrapped().soft(),
    }
}

fn which(add: &Wizard, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.printers;
    let columns = Columns::new([
        Column::growing("name", "Printer", sizes.name).unsorted(),
        Column::new("where", "Where", sizes.place).unsorted(),
        Column::new("needs", "What it needs", sizes.needs).unsorted(),
    ])
    .fit(cx, LIST);
    let list = List::new(LIST, add.found.len())
        .name("Printers")
        .columns(&columns)
        .selection(&Selection::maybe(chosen(add)))
        .show(cx, |at| {
            let found = &add.found[at];
            let cells = [
                named("print", found.name.as_str(), false),
                text(if found.usb { "USB" } else { "Network" }),
                text(if found.needs_driver {
                    "A driver"
                } else {
                    "Nothing"
                }),
            ];
            columns
                .row(cx, cells)
                .id(format!("add.found.{at}"))
                .role(Kit::ListItem)
                .name(found.name.as_str())
        })
        .surface(Part::Sunk)
        .first_focus()
        .bar_when_needed()
        .height(sizes.found);
    let otherwise = match (add.found.is_empty(), add.looked) {
        (true, false) => "Looking for printers…",
        _ => "A printer appears here as soon as it is switched on.",
    };
    column([
        list,
        says(add, otherwise),
        spacer(),
        row([
            text("It isn't in the list?"),
            button("add.by-address", "By its address…").rigid(),
        ])
        .gap(10.0)
        .align(Align::Center),
    ])
    .gap(8.0)
}

fn address(add: &Wizard) -> View {
    column([
        text("Address:"),
        text_field("add.address", add.typed.as_str())
            .name("Address")
            .first_focus(),
        says(add, "Such as 192.168.1.20 or printer.local"),
    ])
    .gap(8.0)
}

fn driver(add: &Wizard) -> View {
    column([
        paragraph(format!(
            "{} can't print without one, and Doma can't add drivers yet. A later version will.",
            add.name
        ))
        .id("add.driver"),
        paragraph(
            "Printers with AirPrint, Mopria or IPP Everywhere on the box need none. Most that were sold in the last ten \
             years are among them, if they are connected over the network.",
        ),
    ])
    .gap(10.0)
}

fn ready(add: &Wizard) -> View {
    column([
        text("Ready to print")
            .text(Type::Heading)
            .role(Kit::Heading),
        gap(4.0),
        text("What should it be called?"),
        text_field("add.name", add.name.as_str())
            .name("What should it be called?")
            .first_focus(),
        check_box("add.default", "Use this one from now on", add.default),
        check_box("add.test", "Print a test page", add.test),
        spacer(),
        paragraph("Firefox and your other apps can print on it at once."),
    ])
    .gap(7.0)
}
