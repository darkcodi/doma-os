//! The folder: an icon for each printer, what the selected one does at the left, and the page while printing is off.

use crate::app::{ADD, Ask, Printers, Printing, Shape, goes};
use doma_printing::{Printer, words};
use doma_toolkit::*;

pub const MAIN: &str = "printers";
/// A message or a question in front of it.
pub const ASK: &str = "printers.ask";
pub const LIST: &str = "printers.list";

pub fn spec() -> WindowSpec {
    let [width, height] = Look::built_in().size.open.printers;
    WindowSpec::new(MAIN, "Printers", width, height)
        .icon("print")
        .min_size(360.0, 260.0)
}

pub fn main(app: &Printers, cx: &ViewCx) -> View {
    let content = match (app.printing(), &app.look) {
        (Printing::On, Some(_)) => printers(app, cx),
        (Printing::On, None) => match app.trouble {
            Some(trouble) => page(
                "Printing doesn't work right now",
                [words::trouble(trouble)],
                [
                    button("printers.try-again", "Try Again"),
                    button("printers.events", "Event Viewer"),
                ],
            ),
            None => column([]).surface(Part::Field).grow(),
        },
        (Printing::Waits, _) => page(
            "Printing isn't on yet",
            [
                "It is in your profile. What it takes is downloaded once, and then you activate it.",
                "The printers show up here as soon as that is done.",
            ],
            [button("printers.changes", "Your changes…")],
        ),
        (Printing::Off, _) if app.known.is_none() => column([]).surface(Part::Field).grow(),
        (Printing::Off, _) => page(
            "Printing is off",
            [
                "Turn it on, and Doma looks for printers in your network and on your USB ports.",
                "What it takes is downloaded once and then activated.",
            ],
            [button("printers.on", "Turn On…")],
        ),
    };
    let [count, state] = status(app);
    column([
        menu_bar_with_logo(menus(app)),
        tool_bar([
            tool("printers.back", "back").words("Back"),
            tool("printers.forward", "forward")
                .tip("Forward")
                .disabled(true),
            tool("printers.up", "up").tip("Up"),
            tool_line(),
            tool("printers.search", "search").words("Search"),
            tool_line(),
            tool("printers.views", "views")
                .tip("Views")
                .only_drop()
                .disabled(app.look.is_none()),
        ]),
        address_bar(
            "printers.address",
            "print",
            app.typed.as_deref().unwrap_or("Printers"),
        ),
        row([pane(app, cx), content])
            .surface(Part::Sunk)
            .align(Align::Stretch)
            .min_height(0.0)
            .grow(),
        status_bar([count, state]),
    ])
}

fn page<const N: usize, const M: usize>(title: &str, lines: [&str; N], foot: [View; M]) -> View {
    let title = text(title)
        .id("printers.off")
        .text(Type::Heading)
        .role(Kit::Heading)
        .wrapped();
    let lines = lines.map(paragraph);
    let foot = foot.map(View::rigid).into_iter().chain([spacer()]);
    let all = std::iter::once(title).chain(lines).chain([row(foot)
        .wrap()
        .gap(6.0)
        .line_gap(6.0)
        .margins(6.0, 0.0, 0.0, 0.0)]);
    let inside = column(all).gap(8.0).padding(16.0);
    column([scroll("printers.page", inside).bar_when_needed().grow()])
        .surface(Part::Field)
        .min_width(0.0)
        .grow()
}

fn status(app: &Printers) -> [View; 2] {
    let state = |words: &str| label("printers.state", words);
    if app.printing() != Printing::On || app.look.is_none() {
        let committed = match app.known.as_ref().map(|known| known.uncommitted) {
            None => state(""),
            Some(0) => state("Everything is committed"),
            Some(count) => {
                let words = match count {
                    1 => "1 change is not committed".to_owned(),
                    count => format!("{count} changes are not committed"),
                };
                link("printers.committed", words).align_self(Align::Center)
            }
        };
        return [label("printers.count", ""), committed];
    }
    let printers = app.printers();
    let needs = app.look.as_ref().map_or(0, |look| {
        let mut all = printers.iter();
        all.by_ref()
            .filter(|printer| words::needs_somebody(look, printer))
            .count()
    });
    let count = match printers.len() {
        0 => "No printers yet".to_owned(),
        1 => "1 printer".to_owned(),
        count => format!("{count} printers"),
    };
    let needs = match needs {
        0 => String::new(),
        1 => "1 needs you".into(),
        count => format!("{count} need you"),
    };
    [label("printers.count", count), state(&needs)]
}

/// The words at the left: about the folder, or the printer that is selected.
fn pane(app: &Printers, cx: &ViewCx) -> View {
    let about = match (app.selected(), &app.look) {
        (Some(printer), Some(look)) => {
            let mut about = vec![
                paragraph(printer.name.as_str())
                    .text(Type::Strong)
                    .role(Role::None),
                gap(4.0),
                paragraph(words::does(look, printer)).id("printers.does"),
            ];
            about.extend(words::waiting(look, printer).map(paragraph));
            about.push(paragraph(place(printer)));
            about.push(gap(8.0));
            let pause = match goes(printer) {
                true => ("pause", "Pause"),
                false => ("go-on", "Go on"),
            };
            let links = [
                ("open", "See what waits"),
                ("test", "Print a test page"),
                pause,
                ("properties", "Properties"),
            ];
            about.extend(links.map(|(id, words)| link(format!("printers.link.{id}"), words)));
            about
        }
        _ if app.chosen.as_deref() == Some(ADD) => vec![paragraph(
            "Finds the printers that are switched on, in your network or plugged in.",
        )],
        (_, Some(_)) if !app.printers().is_empty() => {
            vec![paragraph("Select a printer to see what it does.")]
        }
        _ => vec![paragraph("Printers that you add show up here.")],
    };
    let pane = side_pane("printers.pane", "print", "Printers", about, []);
    let whole = Len::Part(1.0);
    let pane = pane.width(whole).min_height(whole);
    column([scroll("printers.pane.scroll", pane).bar_when_needed()])
        .width(cx.look().size.pane.width)
        .rigid()
}

/// `In the network, Study`
pub fn place(printer: &Printer) -> String {
    let way = match words::is_on_usb(printer) {
        true => "On USB",
        false => "In the network",
    };
    match printer.place.as_str() {
        "" => way.into(),
        place => format!("{way}, {place}"),
    }
}

/// A printer with what is to know at one glance: the tick at the default one, and a warning at one that needs somebody.
fn picture(app: &Printers, printer: Option<&Printer>, size: f32) -> View {
    let badge = |name: &str| icon(name, size);
    let mut parts = vec![icon("print", size)];
    match printer {
        None => parts.push(badge("badge-add").at(0.0, 0.0)),
        Some(printer) => {
            let look = app.look.as_ref();
            if printer.default {
                // A little beside the printer, as it always was.
                let beside = size / 32.0;
                parts.push(badge("badge-default").at(-3.0 * beside, -2.0 * beside));
            }
            if look.is_some_and(|look| words::needs_somebody(look, printer)) {
                parts.push(badge("badge-warning").at(0.0, 0.0));
            }
        }
    }
    stack(parts).size(size, size).rigid()
}

fn printers(app: &Printers, cx: &ViewCx) -> View {
    let all = app.printers();
    let printer = |at: usize| at.checked_sub(1).and_then(|at| all.get(at)).copied();
    let selection = Selection::maybe(app.row());
    let of = |view: View, printer: Option<&Printer>| {
        let id = printer.map_or(ADD, |printer| printer.id.as_str());
        let name = printer.map_or("Add Printer", |printer| printer.name.as_str());
        view.id(format!("printers.printer.{id}"))
            .role(Kit::ListItem)
            .name(name)
            .with_menu()
    };
    let view = match app.shape {
        Shape::Large => {
            let icons = Icons::new(LIST, all.len() + 1)
                .name("Printers")
                .selection(&selection)
                .typing();
            icons.show(cx, |at| {
                let printer = printer(at);
                let name = printer.map_or("Add Printer", |printer| printer.name.as_str());
                let size = cx.look().size.icon;
                of(picture_cell(picture(app, printer, size), name, cx), printer)
            })
        }
        Shape::Details => {
            let sizes = &cx.look().size.printers;
            let columns = Columns::new([
                Column::growing("name", "Name", sizes.name).unsorted(),
                Column::new("state", "State", sizes.state).unsorted(),
            ])
            .fit(cx, LIST);
            let list = List::new(LIST, all.len() + 1)
                .name("Printers")
                .columns(&columns)
                .selection(&selection)
                .typing();
            list.show(cx, |at| {
                let printer = printer(at);
                let name = printer.map_or("Add Printer", |printer| printer.name.as_str());
                let does = printer.zip(app.look.as_ref());
                let does = does.map(|(printer, look)| words::does(look, printer));
                let name = row([
                    picture(app, printer, cx.look().size.icon_small),
                    item_name(name),
                ])
                .gap(3.0);
                let cells = [name, text(does.unwrap_or_default())];
                of(columns.row(cx, cells), printer)
            })
        }
    };
    view.with_menu().first_focus().bar_when_needed().grow()
}

/// Everything that one can do with the selected printer, in the menu **File** and that of its icon.
pub fn printer_menu(app: &Printers) -> Vec<MenuItem> {
    let Some(printer) = app.selected() else {
        return vec![
            MenuItem::new("printers.add", "Add Printer…")
                .bold()
                .enabled(app.look.is_some()),
        ];
    };
    let mut items = vec![
        MenuItem::new("printers.do.open", "Open")
            .keys("Alt+O")
            .bold(),
        MenuItem::line(),
    ];
    items.extend(for_printer("printers.do", printer));
    items.extend([
        MenuItem::line(),
        MenuItem::new("printers.do.remove", "Remove…").keys("Delete"),
        MenuItem::line(),
        MenuItem::new("printers.do.properties", "Properties").keys("Alt+Return"),
    ]);
    items
}

/// The lines about a printer that the window with what waits has, too.
pub fn for_printer(id: &str, printer: &Printer) -> Vec<MenuItem> {
    let item = |what: &str, words: &str| MenuItem::new(format!("{id}.{what}"), words);
    vec![
        item("default", "Use this one unless I choose another")
            .checked(printer.default)
            .disabled(printer.default),
        match goes(printer) {
            true => item("pause", "Pause printing"),
            false => item("go-on", "Go on printing"),
        },
        item("test", "Print a test page"),
    ]
}

pub fn shapes(app: &Printers) -> Vec<MenuItem> {
    let one = |shape, id: &str, name: &str| {
        MenuItem::new(format!("printers.{id}"), name)
            .chosen(app.shape == shape)
            .enabled(app.look.is_some())
    };
    vec![
        one(Shape::Large, "large", "Large Icons"),
        one(Shape::Details, "details", "Details"),
    ]
}

/// Behind the arrow of the address bar.
pub fn places() -> Vec<MenuItem> {
    vec![MenuItem::new("printers.panel", "Control Panel").icon("settings")]
}

fn menus(app: &Printers) -> Vec<Menu> {
    let mut file = printer_menu(app);
    if app.selected().is_some() {
        file.extend([
            MenuItem::line(),
            MenuItem::new("printers.add", "Add Printer…"),
        ]);
    }
    file.extend([
        MenuItem::line(),
        MenuItem::new("printers.close", "Close").keys("Alt+W"),
    ]);
    let tools = [
        MenuItem::new("printers.panel", "Control Panel"),
        MenuItem::new("printers.services", "Turn printing on or off…"),
        MenuItem::line(),
        MenuItem::new("printers.changes", "Your changes…"),
    ];
    vec![
        Menu::new("printers.menu.file", "File", file),
        Menu::new("printers.menu.view", "View", shapes(app)),
        Menu::new("printers.menu.tools", "Tools", tools),
        Menu::help("printers"),
    ]
}

/// The window in front of the folder.
pub fn ask(app: &Printers) -> View {
    match &app.ask {
        Some(Ask::Say(title, text)) => alert(
            "ask",
            "warning",
            title.as_str(),
            text.as_str(),
            [button("ask.ok", "OK").on_return().on_escape()],
        ),
        Some(Ask::Remove { id, driver, too }) => {
            let name = app.printer(id).map_or(id.as_str(), |p| p.name.as_str());
            let title = format!("Remove “{name}”?");
            let more =
                "What waits for it isn't printed any more. You can add it again at any time.";
            let mut words = vec![
                paragraph(title.as_str()).id("ask.question"),
                gap(6.0),
                paragraph(more).id("ask.more"),
            ];
            if let Some(driver) = driver {
                let offer = format!("Remove its driver, {}, too", driver.title());
                words.extend([
                    gap(10.0),
                    check_box("ask.driver", offer, *too),
                    paragraph("No other printer needs it. Your changes activates that.").soft(),
                ]);
            }
            let foot = [
                button("ask.cancel", "Cancel").on_escape(),
                button("ask.remove", "Remove").on_return(),
            ];
            in_the_middle(dialog("question", words, foot))
                .id("ask")
                .name(title)
                .role(Kit::AlertDialog)
        }
        None => View::new(),
    }
}
