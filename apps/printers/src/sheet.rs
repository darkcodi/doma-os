//! The properties of a printer. What is changed counts at once.

use crate::app::Sheet;
use doma_printing::{Printer, words};
use doma_toolkit::*;

/// In front of the ID of the printer, in the name of the window.
pub const WINDOW: &str = "properties:";

pub fn spec(id: &str, name: &str, parent: &str) -> WindowSpec {
    let [width, height] = Look::built_in().size.open.printer;
    let title = format!("{name} Properties");
    let mut spec = WindowSpec::dialog(format!("{WINDOW}{id}"), title, parent, width).icon("print");
    spec.size = Extent::Fixed(width, height);
    spec
}

pub fn view(sheet: &Sheet, printer: &Printer) -> View {
    let close = button("printer.close", "Close").on_escape();
    let tabs = [Choice::new("General").id("printer.general")];
    doma_toolkit::sheet("printer", 0, tabs, general(sheet, printer), [close])
}

fn general(sheet: &Sheet, printer: &Printer) -> View {
    let sizes = &Look::built_in().size.printers;
    let name = sheet.name.as_deref().unwrap_or(&printer.name);
    let place = sheet.place.as_deref().unwrap_or(&printer.place);
    let says = |known: Option<bool>| match known {
        Some(true) => "Yes",
        Some(false) => "No",
        None => "The printer doesn't say",
    };
    let paper = words::paper(printer);
    let paper = if paper.is_empty() {
        "The printer doesn't say"
    } else {
        &paper
    };
    let fact = |id: &str, name: &str, value: &str| {
        row([
            text(name).width(sizes.fact).rigid(),
            label(format!("printer.{id}"), value).cut_end().grow(),
        ])
    };
    let model = printer.model.as_str();
    let field =
        |id: &str, words: &str, name: &str| text_field(id, words).name(name).tells_leave().grow();
    column([
        row([icon("print", 32.0), field("printer.name", name, "Name")])
            .gap(12.0)
            .align(Align::Center),
        form([
            line("Place:", field("printer.place", place, "Place")),
            line(
                "Model:",
                label("printer.model", model)
                    .tooltip(model)
                    .cut_end()
                    .grow(),
            ),
        ])
        .label_width(Track::Is(Len::Px(sizes.label))),
        group(
            "printer.can",
            "What it can do",
            [column([
                fact("color", "Color:", says(printer.color)),
                fact("sides", "Both sides:", says(printer.both_sides)),
                fact("paper", "Paper:", paper),
            ])
            .gap(2.0)],
        ),
        check_box(
            "printer.default",
            "Use this one unless I choose another",
            printer.default,
        ),
        spacer(),
        row([
            button("printer.test", "Print a Test Page").rigid(),
            spacer(),
        ]),
    ])
    .gap(9.0)
    .grow()
}
