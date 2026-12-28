//! What the print window shows.

use crate::app::{MAIN, Print, Stage, Target, Which};
use crate::choice::{Margins, called};
use doma_pages::{CM, Form};
use doma_printing::{Look as Printers, Printer, words};
use doma_toolkit::*;
use std::sync::Arc;

/// It is a dialog of the window that asks, wherever that is.
pub fn window(of: &str) -> WindowSpec {
    let [width, height] = Look::built_in().size.print.window;
    WindowSpec {
        min_size: (0.0, 0.0),
        resizable: false,
        of_another: Some(of.to_owned()).filter(|of| !of.is_empty()),
        ..WindowSpec::new(MAIN, "Print", width, height).icon("print")
    }
}

/// What a page is on: its white, a thin line around it, and a shadow.
#[derive(Debug, Clone, PartialEq)]
struct Sheet {
    drawn: Option<Arc<Picture>>,
    shadow: f32,
}

impl Control for Sheet {
    fn draw(&self, cx: &mut DrawCx) {
        let all = cx.rect();
        let by = (self.shadow * cx.scale()).round() as i32;
        let page = Rect {
            width: all.width - by,
            height: all.height - by,
            ..all
        };
        let shadow = Rect {
            x: page.x + by,
            y: page.y + by,
            ..page
        };
        cx.fill(shadow, cx.color(Paint::Dark));
        cx.fill(page, cx.color(Paint::Ink));
        cx.fill(page.inset(1), cx.color(Paint::Doc));
        if let Some(drawn) = &self.drawn {
            cx.picture(drawn.clone(), page.inset(1));
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Ground;

impl Control for Ground {
    fn draw(&self, cx: &mut DrawCx) {
        cx.fill(cx.rect(), cx.color(Paint::Shadow));
    }
}

/// How large a page is in the window, at this scale: as large as there is room for.
pub fn sheet(form: &Form, scale: f32) -> (u32, u32) {
    let [width, height] = Look::built_in().size.print.page;
    let by = (width / form.width).min(height / form.height) * scale;
    let pixels = |length: f32| (length * by).round().max(1.0) as u32;
    (pixels(form.width), pixels(form.height))
}

fn page(app: &Print, cx: &ViewCx) -> View {
    let form = app.form();
    let side = sheet(&form, cx.scale());
    if !cx.is_trial() {
        app.side.set(side);
    }
    let shadow = cx.look().size.print.shadow;
    let logical = |pixels: u32| pixels as f32 / cx.scale();
    let more = 2.0 / cx.scale() + shadow;
    let sheet = Sheet {
        drawn: app.shown(),
        shadow,
    };
    let name = match app.is_text() {
        true => format!("Page {}", app.page + 1),
        false => app.title(),
    };
    View::of("print.page", Kit::Image, sheet)
        .name(name)
        .size(logical(side.0) + more, logical(side.1) + more)
        .rigid()
}

/// `Ready. In the network, Study`
pub fn state(look: &Printers, printer: &Printer) -> String {
    let way = match words::is_on_usb(printer) {
        true => "On USB",
        false => "In the network",
    };
    let place = match printer.place.is_empty() {
        true => String::new(),
        false => format!(", {}", printer.place),
    };
    format!("{}. {way}{place}", words::does(look, printer))
}

fn cm(points: f32) -> String {
    format!("{:.1}", points / CM)
}

/// The printer, and what it can do.
fn target(app: &Print) -> View {
    let printers = app.printers();
    let names = printers
        .iter()
        .map(|printer| Choice::new(&printer.name).icon("print"));
    let all = names.chain([Choice::new("PDF file").icon("pdf")]);
    let chosen = match &app.target {
        Some(Target::File) => Some(printers.len()),
        Some(Target::Printer(id)) => printers.iter().position(|printer| printer.id == *id),
        None => None,
    };
    let state = match (&app.look, app.printer(), &app.target) {
        (Some(Ok(look)), Some(printer), _) => state(look, printer),
        (_, _, Some(Target::File)) => "Saves the pages as a file.".into(),
        _ => "Asking for your printers".into(),
    };
    let sizes = &Look::built_in().size.print;
    let mut lines = vec![
        line(
            "Printer:",
            drop_down("print.printer", chosen, all)
                .name("Printer")
                .grow(),
        ),
        line("", label("print.state", state).soft().grow()),
    ];
    let nothing = match (&app.look, app.is_on) {
        (_, false) => Some(("Printing is off.", "Turn On…")),
        (Some(Ok(_)), true) if printers.is_empty() => Some(("No printer yet.", "Add Printer…")),
        (Some(Err(_)), true) => Some(("No printer answers.", "Open Printers")),
        _ => None,
    };
    if let Some((words, leads)) = nothing {
        let words = row([text(words), link("print.add", leads)]).gap(6.0);
        lines.push(line("", words));
    }
    if app.printer().is_some() {
        let copies = number_field("print.copies", f64::from(app.copies), 1.0..=99.0);
        lines.push(line("Copies:", copies.name("Copies").width(sizes.copies)));
    }
    let sides = app
        .can_do_both_sides()
        .then(|| check_box("print.both-sides", "On both sides", app.both_sides).rigid());
    let colors = app
        .can_do_colors()
        .then(|| check_box("print.without-colors", "Without colors", app.without_colors).rigid());
    let can: Vec<View> = sides.into_iter().chain(colors).collect();
    if !can.is_empty() {
        lines.push(line("", row(can).gap(12.0)));
    }
    form(lines).label_width(Track::Is(sizes.words.into()))
}

fn pages(app: &Print) -> View {
    let all = match app.whole {
        Some(1) => "All, 1 page".to_owned(),
        Some(count) => format!("All, {count} pages"),
        None => "All".to_owned(),
    };
    let sizes = &Look::built_in().size.print;
    let only = row([
        radio("print.pages.only", "Only:", app.which == Which::Only).rigid(),
        text_field("print.which", app.typed.as_str())
            .name("Which pages")
            .tooltip("Such as 2, or 1-3, 5")
            .width(sizes.which),
    ]);
    let choices = [
        radio("print.pages.all", all, app.which == Which::All),
        radio(
            "print.pages.selected",
            "What is selected",
            app.which == Which::Selected,
        )
        .disabled(!app.has_selection()),
        // Both begin at the top, and so their words stand on one line.
        only.gap(6.0).align(Align::Start),
    ];
    let choices = radios("print.pages", "Pages", choices);
    group("print.pages.group", "Pages", [choices])
}

/// How large a picture is on the page.
fn size(app: &Print) -> View {
    let form = app.form();
    let own = app.picture_size().map(doma_pages::own_size);
    let words = match own {
        Some((width, height)) => format!("Its own size, {} × {} cm", cm(width), cm(height)),
        None => "Its own size".into(),
    };
    let [top, right, bottom, left] = form.margins;
    let fits = own.is_some_and(|(width, height)| {
        width <= form.width - left - right && height <= form.height - top - bottom
    });
    let choices = [
        radio(
            "print.size.page",
            "As large as the page allows",
            !(app.own_size && fits),
        ),
        radio("print.size.own", words, app.own_size && fits).disabled(!fits),
    ];
    let choices = radios("print.size", "Size on the page", choices);
    group("print.size.group", "Size on the page", [choices])
}

fn paper(app: &Print) -> View {
    let (setup, papers) = (&app.setup, app.papers());
    let at = papers.iter().position(|paper| *paper == setup.paper);
    let margins = Margins::ALL.iter().position(|own| *own == setup.margins);
    let ways = [
        radio("print.portrait", "Portrait", !setup.lies),
        radio("print.landscape", "Landscape", setup.lies),
    ];
    let words = Look::built_in().size.print.words - 9.0;
    let lines = form([
        line(
            "Paper:",
            drop_down("print.paper", at, papers.iter().map(|paper| called(*paper)))
                .name("Paper")
                .grow(),
        ),
        line("", radios_across("print.way", "Direction", ways)),
        line(
            "Margins:",
            drop_down("print.margins", margins, Margins::ALL.map(Margins::name))
                .name("Margins")
                .grow(),
        ),
    ]);
    let mut all = vec![lines.label_width(Track::Is(words.into()))];
    if app.is_text() {
        all.push(check_box(
            "print.head",
            "Name of the file at the top",
            setup.head,
        ));
        all.push(check_box(
            "print.foot",
            "Page number at the bottom",
            setup.foot,
        ));
    }
    group("print.paper.group", "Page", [column(all).gap(7.0)])
}

/// The line below the page: which one it is, or how large the picture gets.
fn below(app: &Print) -> View {
    let all = match (app.is_text(), app.picture_size()) {
        (true, _) => {
            let words = match app.count() {
                Some(count) => format!("Page {} of {count}", app.page + 1),
                None => format!("Page {}", app.page + 1),
            };
            let turn = |id: &str, sign: &str, name: &str, forward: bool| {
                tool(id, sign)
                    .name(name)
                    .enabled(app.beside(forward).is_some())
            };
            vec![
                turn("print.back", "back", "Page before", false),
                label("print.place", words),
                turn("print.next", "forward", "Next page", true),
            ]
        }
        (false, Some(pixels)) => {
            let place = doma_pages::place(&app.form(), pixels, app.own_size);
            let (width, height) = (cm(place.width), cm(place.height));
            let words = format!("The picture is {width} × {height} cm on paper");
            vec![label("print.place", words).soft()]
        }
        _ => Vec::new(),
    };
    row(all)
        .gap(8.0)
        .align(Align::Center)
        .justify(Justify::Center)
        .height(Look::built_in().size.print.turn)
}

pub fn main(app: &Print, cx: &ViewCx) -> View {
    let what = if app.is_text() { pages(app) } else { size(app) };
    let left = column([target(app), what, paper(app)])
        .gap(10.0)
        .width(cx.look().size.print.left)
        .rigid();
    let middle = column([page(app, cx)])
        .align(Align::Center)
        .justify(Justify::Center)
        .pinned(0.0, 0.0, 0.0, 0.0);
    let ground = View::of("", Role::None, Ground).pinned(0.0, 0.0, 0.0, 0.0);
    let ground = stack([ground, middle]).surface(Part::Sunk).grow();
    let go = match &app.target {
        Some(Target::File) => "Save…",
        _ => "Print",
    };
    let foot = buttons([
        button("print.go", go).enabled(app.can_go()).on_return(),
        button("print.cancel", "Cancel")
            .enabled(app.stage == Stage::Choosing)
            .on_escape(),
    ]);
    let right = column([ground, below(app)]).gap(4.0).grow();
    column([
        row([left, right]).gap(12.0).align(Align::Stretch).grow(),
        foot,
    ])
    .gap(10.0)
    .padding(12.0)
}

pub fn trouble(what: &str, why: &str) -> View {
    let close = button("print.trouble.close", "OK").on_return().on_escape();
    alert("print.trouble", "warning", what, why, [close])
}
