//! What waits for a printer, in a window of its own that can stay open.

use crate::app::{Queue, can, goes};
use crate::view::for_printer;
use doma_printing::{Document, Look as Now, Printer, words};
use doma_toolkit::*;

/// In front of the ID of the printer, in the name of the window.
pub const WINDOW: &str = "queue:";
pub const LIST: &str = "queue.documents";

pub fn spec(id: &str, name: &str) -> WindowSpec {
    let [width, height] = Look::built_in().size.open.queue;
    WindowSpec::new(format!("{WINDOW}{id}"), name, width, height)
        .icon("print")
        .min_size(360.0, 150.0)
}

fn chosen<'a>(queue: &Queue, look: &'a Now) -> Option<&'a Document> {
    let mut all = look.of(&queue.id);
    all.find(|document| Some(document.number) == queue.chosen)
}

pub fn view(queue: &Queue, printer: &Printer, look: &Now, cx: &ViewCx) -> View {
    let all: Vec<&Document> = look.of(&queue.id).collect();
    let chosen = chosen(queue, look);
    // The tools are for the document that is selected, and without one for the printer.
    let (pause, go_on, again) =
        chosen.map_or((goes(printer), !goes(printer), false), |one| can(one.stage));
    let sizes = &cx.look().size.printers;
    let columns = Columns::new([
        Column::growing("document", "Document", sizes.document).unsorted(),
        Column::new("state", "State", sizes.state).unsorted(),
        Column::new("pages", "Pages", sizes.pages)
            .right()
            .unsorted(),
        Column::new("size", "Size", sizes.kilobytes)
            .right()
            .unsorted(),
        Column::new("since", "Since", sizes.since).unsorted(),
    ])
    .fit(cx, LIST);
    let row = queue
        .chosen
        .and_then(|number| all.iter().position(|one| one.number == number));
    let list = List::new(LIST, all.len())
        .name("Documents")
        .columns(&columns)
        .selection(&Selection::maybe(row))
        .show(cx, |at| {
            let one = all[at];
            let cells = [
                named(icon_of(&one.title), one.title.as_str(), false),
                text(words::stage(one, Some(printer))),
                text(one.pages.map(|pages| pages.to_string()).unwrap_or_default()),
                text(size(one.kilobytes)),
                text(since(one.since, cx.now())),
            ];
            columns
                .row(cx, cells)
                .id(format!("queue.document.{}", one.number))
                .role(Kit::ListItem)
                .name(one.title.as_str())
                .with_menu()
        })
        .surface(Part::Sunk)
        .first_focus()
        .bar_when_needed()
        .grow();
    let count = match all.len() {
        0 => "Nothing waits".to_owned(),
        1 => "1 document".to_owned(),
        count => format!("{count} documents"),
    };
    column([
        menu_bar(menus(queue, printer, look)),
        tool_bar([
            tool("queue.pause", "time").words("Pause").disabled(!pause),
            tool("queue.go-on", "forward")
                .words("Go on")
                .disabled(!go_on),
            tool_line(),
            tool("queue.again", "refresh")
                .words("Start again")
                .disabled(!again),
            tool("queue.cancel", "delete")
                .words("Cancel")
                .disabled(chosen.is_none()),
        ]),
        list,
        match queue.short {
            true => View::new(),
            false => status_bar([
                label("queue.count", count),
                label("queue.state", state(printer))
                    .cut_end()
                    .width(sizes.state_line),
            ]),
        },
    ])
}

/// `Ready, 58% toner left`
fn state(printer: &Printer) -> String {
    if let Some(problem) = words::problem(printer) {
        let mut letters = problem.what.chars();
        let first = letters.next().map(|letter| letter.to_ascii_uppercase());
        return first.into_iter().chain(letters).collect();
    }
    match (goes(printer), words::left(printer)) {
        (false, _) => "Paused".into(),
        (true, Some(left)) => format!("Ready, {left}"),
        (true, None) => "Ready".into(),
    }
}

pub fn document_menu(queue: &Queue, look: &Now) -> Vec<MenuItem> {
    let one = chosen(queue, look);
    let (pause, go_on, again) = one.map_or((false, false, false), |one| can(one.stage));
    let item = |id: &str, words: &str, on: bool| {
        MenuItem::new(format!("queue.{id}"), words).enabled(on && one.is_some())
    };
    vec![
        item("pause", "Pause", pause),
        item("go-on", "Go on", go_on),
        item("again", "Start again", again),
        MenuItem::line(),
        item("cancel", "Cancel", true).keys("Delete"),
    ]
}

fn menus(queue: &Queue, printer: &Printer, look: &Now) -> Vec<Menu> {
    let mut of_printer = for_printer("queue.printer", printer);
    of_printer.extend([
        MenuItem::line(),
        MenuItem::new("queue.cancel-all", "Cancel all documents")
            .enabled(look.of(&queue.id).next().is_some()),
        MenuItem::line(),
        MenuItem::new("queue.printer.properties", "Properties"),
        MenuItem::line(),
        MenuItem::new("queue.close", "Close").keys("Alt+W"),
    ]);
    vec![
        Menu::new("queue.menu.printer", "Printer", of_printer),
        Menu::new(
            "queue.menu.document",
            "Document",
            document_menu(queue, look),
        ),
        Menu::new(
            "queue.menu.view",
            "View",
            [MenuItem::new("queue.status-bar", "Status Bar").checked(!queue.short)],
        ),
        Menu::help("queue"),
    ]
}

/// What a title says about what it is. Apps send no more than that.
fn icon_of(title: &str) -> &'static str {
    let title = title.to_lowercase();
    let ends = |all: &[&str]| all.iter().any(|end| title.ends_with(end));
    match () {
        () if ends(&[".pdf"]) => "pdf",
        () if ends(&[" firefox", ".html", ".htm"]) || title.starts_with("http") => "web",
        () if ends(&[".png", ".jpg", ".jpeg", ".gif", ".webp", ".tif", ".tiff"]) => "image",
        () if ends(&[".ods", ".xls", ".xlsx", ".csv"]) => "sheet",
        () if ends(&[".odp", ".ppt", ".pptx"]) => "slides",
        () if ends(&[".txt", ".md"]) => "text",
        () => "document",
    }
}

fn size(kilobytes: u32) -> String {
    match kilobytes {
        0 => String::new(),
        1..1000 => format!("{kilobytes} KB"),
        _ => format!("{:.1} MB", f64::from(kilobytes) / 1000.0),
    }
}

/// `14:04`, and the day if it wasn't today.
fn since(seconds: Option<i64>, now: &jiff::ZonedDateTime) -> String {
    let time = seconds.and_then(|seconds| jiff::Timestamp::from_second(seconds).ok());
    let Some(time) = time.map(|time| time.to_zoned_datetime(now.time_zone().clone())) else {
        return String::new();
    };
    let shape = if time.date() == now.date() {
        "%H:%M"
    } else {
        "%-d %b"
    };
    time.strftime(shape).to_string()
}
