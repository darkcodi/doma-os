//! What Doma Update looks like. Reads the model and decides nothing.

use crate::app::UpdatesApp;
use crate::model::{Line, Main, Sign, Window};
use doma_software::parts;
use doma_toolkit::{
    Align, Column, Columns, List, Look, Menu, MenuItem, Paint, Part, Selection, Type, View, ViewCx,
    WindowSpec, button, check_box, column, icon, label, link, menu_bar, named_with, row, scroll,
    spacer, text,
};

pub const MAIN: &str = "updates";
pub const QUESTION: &str = "question";
pub const LIST: &str = "updates.list";
/// Four lines of words below the list.
const BELOW: f32 = 76.0;

pub fn columns() -> Columns {
    Columns::new([
        Column::growing("name", "Name", 150.0).unsorted(),
        Column::new("from", "You have", 88.0).unsorted(),
        Column::new("to", "New", 88.0).unsorted(),
        Column::new("kind", "Kind", 96.0).unsorted(),
    ])
}

pub fn windows(app: &UpdatesApp) -> Vec<WindowSpec> {
    let [width, height] = Look::built_in().size.open.updates;
    // With two lines about a service above it, the list still shows the names of its columns and two rows.
    let main = WindowSpec::new(MAIN, "Doma Update", width, height).min_size(440.0, 300.0);
    let question = app
        .model
        .question()
        .map(|_| WindowSpec::alert(QUESTION, "Keep this version?", MAIN));
    std::iter::once(main).chain(question).collect()
}

pub fn view(app: &UpdatesApp, window: &str, cx: &ViewCx) -> View {
    if window == QUESTION {
        return app
            .model
            .question()
            .map_or_else(View::new, |version| parts::keep_version(version, true));
    }
    let window = app.model.window(cx.now());
    let menus = menu_bar([
        Menu::new(
            "updates.menu.file",
            "File",
            [
                MenuItem::new("updates.check", "Check now").enabled(window.can_check),
                MenuItem::new("updates.history", "History"),
                MenuItem::line(),
                MenuItem::new("updates.close", "Close").keys("Alt+W"),
            ],
        ),
        Menu::help("updates"),
    ]);
    let service = app.model.service_trouble().map(|trouble| {
        parts::trouble_bar("updates.service", trouble, "updates.try-again", "Try again")
    });
    let content = service
        .into_iter()
        .chain([heading(&window), list(app, &window, cx)])
        .chain(below(&window))
        .chain([foot(&window)]);
    column([
        menus,
        column(content)
            .gap(10.0)
            .paddings(7.0, 8.0, 8.0, 8.0)
            .grow(),
    ])
}

fn heading(window: &Window) -> View {
    let right = match window.progress {
        Some(percent) => parts::percent("updates.progress", &window.title, percent),
        None => button("updates.check", "Check now").enabled(window.can_check),
    };
    let stop = window
        .stop
        .map(|can| button("updates.stop", "Stop").enabled(can));
    row([
        icon("updates", 32.0),
        column([
            label("updates.title", window.title.as_str()).text(Type::Title),
            label("updates.under", window.under.as_str()),
        ])
        .grow(),
        right,
    ]
    .into_iter()
    .chain(stop))
    .gap(12.0)
    .rigid()
}

fn list(app: &UpdatesApp, window: &Window, cx: &ViewCx) -> View {
    if let Some(nothing) = &window.nothing {
        return column([label("updates.nothing", nothing.as_str())])
            .padding(10.0)
            .surface(Part::Sunk)
            .grow();
    }
    let columns = app.columns.fit(cx, LIST);
    List::new(LIST, window.rows.len())
        .name("New versions")
        .selection(&Selection::maybe(app.model.selected()))
        .columns(&columns)
        .show(cx, |at| {
            let line = &window.rows[at];
            // They are tested together and go in together, so nobody can take a tick away.
            let tick = check_box(format!("updates.tick.{}", line.name), "", true)
                .name(format!("{} goes in", line.title))
                .disabled(true)
                .width(13.0);
            let picture = icon(parts::known(icon_of(line), "archive"), 16.0);
            let name = row([tick, picture]).gap(0.0).rigid();
            columns
                .row(
                    cx,
                    [
                        named_with(name, line.title.as_str()),
                        text(line.from.as_str()),
                        text(line.to.as_str()),
                        text(line.kind),
                    ],
                )
                .id(format!("updates.item.{}", line.name))
                .name(line.title.as_str())
                .value(line.to.as_str())
        })
        .bar_when_needed()
        .surface(Part::Sunk)
        .grow()
}

/// What belongs to the selected line, or what somebody has to know before a click.
fn below(window: &Window) -> Option<View> {
    let (sign, words) = match (&window.trouble, &window.note) {
        (Some(trouble), _) => (Some("error"), label("updates.trouble", trouble.as_str())),
        (None, Some(note)) => {
            let sign = match window.sign {
                Sign::Nothing => None,
                Sign::Info => Some("info"),
                Sign::Restart => Some("warning"),
            };
            (sign, label("updates.note", note.as_str()))
        }
        (None, None) if window.rows.is_empty() => return None,
        (None, None) => (
            None,
            text("Select an item to see more about it.").ink(Paint::InkSoft),
        ),
    };
    let sign = sign.map(|name| icon(name, 16.0));
    let words = row(sign.into_iter().chain([words.wrapped().grow()]))
        .align(Align::Start)
        .gap(6.0)
        .paddings(4.0, 8.0, 4.0, 8.0);
    let below = column([scroll("updates.below", words).bar_when_needed().grow()])
        .surface(Part::Sunk)
        .height(BELOW)
        .rigid();
    Some(below)
}

/// The parts of the system have no icon of their own name.
fn icon_of(line: &Line) -> &str {
    match line.name.as_str() {
        "openssl" | "openssh" | "cryptsetup" => "lock",
        "mesa" => "displays",
        "pipewire" | "wireplumber" => "speaker",
        "networkmanager" | "wpa_supplicant" => "wifi",
        "bluez" => "bluetooth",
        "ffmpeg" => "video",
        "linux" | "systemd" | "glibc" | "linux-firmware" => "computer",
        "sudo" => "key",
        "tailscale" | "curl" => "web",
        "xwayland" => "app",
        name => name,
    }
}

fn foot(window: &Window) -> View {
    let (id, name) = match window.main {
        Main::Update => ("updates.install", "Update"),
        Main::Build => ("updates.build", "Build"),
        Main::Activate => ("updates.activate", "Activate"),
        Main::Retry => ("updates.retry", "Retry"),
    };
    let undo = window
        .can_undo
        .then(|| button("updates.undo", "Undo").margins(0.0, 6.0, 0.0, 0.0));
    // The words are pieces of one line, because one of them is a link.
    row([
        text("If you don't like it, the version before is in").rigid(),
        link("updates.history", "History")
            .text(Type::Control)
            .align_self(Align::Center)
            .margins(0.0, 0.0, 0.0, 4.0)
            .rigid(),
        text(".").rigid(),
        spacer(),
    ]
    .into_iter()
    .chain(undo)
    .chain([button(id, name).enabled(window.can_main).on_return()]))
    .rigid()
}
