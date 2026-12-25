//! What Updates looks like. Reads the model and decides nothing.

use crate::app::UpdatesApp;
use crate::model::{Line, Main, Window};
use doma_software::parts;
use doma_toolkit::{
    List, Look, Paint, Part, RichText, Selection, Type, View, ViewCx, WindowSpec, button, column,
    gap, header, icon, label, rich, row, spacer, text,
};

pub const MAIN: &str = "updates";
pub const QUESTION: &str = "question";
pub const LIST: &str = "updates.list";

/// How wide the columns are after the name, as in the design.
const FROM: f32 = 92.0;
const TO: f32 = 92.0;
const KIND: f32 = 118.0;

pub fn windows(app: &UpdatesApp) -> Vec<WindowSpec> {
    let look = Look::built_in();
    let main = WindowSpec::framed(MAIN, "Updates", look.size.open.updates).min_size(460.0, 240.0);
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
    let service = app.model.service_trouble().map(|trouble| {
        parts::trouble_bar("updates.service", trouble, "updates.try-again", "Try again")
    });
    let list = list(app, &window, cx).margins(0.0, 11.0, 0.0, 11.0);
    let below = window
        .trouble
        .as_ref()
        .map(|trouble| {
            label("updates.trouble", trouble.as_str())
                .wrapped()
                .ink(Paint::No)
        })
        .or_else(|| {
            window
                .note
                .as_ref()
                .map(|note| label("updates.note", note.as_str()).wrapped())
        })
        .map(|words| words.margins(9.0, 11.0, 0.0, 11.0).rigid());
    column(
        service
            .into_iter()
            .chain([heading(&window), list])
            .chain(below)
            .chain([foot(&window)]),
    )
}

fn heading(window: &Window) -> View {
    let right = match window.progress {
        Some(percent) => parts::percent("updates.progress", &window.title, percent),
        None => button("updates.check", "Check now").enabled(window.can_check),
    };
    row([
        icon("updates", 40.0),
        column([
            label("updates.title", window.title.as_str()).text(Type::Lead),
            label("updates.under", window.under.as_str()).soft(),
        ])
        .grow(),
        right,
    ])
    .gap(12.0)
    .paddings(12.0, 12.0, 10.0, 12.0)
    .rigid()
}

fn list(app: &UpdatesApp, window: &Window, cx: &ViewCx) -> View {
    if let Some(nothing) = &window.nothing {
        return column([label("updates.nothing", nothing.as_str()).soft()])
            .padding(8.0)
            .surface(Part::Sunk)
            .grow();
    }
    let sizes = &cx.look().size.list;
    let cell = |view: View| view.paddings(0.0, sizes.padding, 0.0, sizes.padding);
    List::new(LIST, window.rows.len())
        .name("New versions")
        .selection(&Selection::maybe(app.model.selected()))
        .header(header([
            cell(text("Name")).grow(),
            cell(text("You have")).width(FROM),
            cell(text("New")).width(TO),
            cell(text("")).width(KIND),
        ]))
        .show(cx, |at| {
            let line = &window.rows[at];
            row([
                cell(row([
                    icon(
                        parts::known(icon_of(line), "archive"),
                        cx.look().size.icon_small,
                    ),
                    text(line.title.as_str()).grow(),
                ]))
                .gap(6.0)
                .grow(),
                cell(text(line.from.as_str()))
                    .text(Type::Number)
                    .soft()
                    .width(FROM),
                cell(text(line.to.as_str())).text(Type::Number).width(TO),
                cell(text(line.kind))
                    .ink(if line.security {
                        Paint::Warn
                    } else {
                        Paint::InkSoft
                    })
                    .width(KIND),
            ])
            .id(format!("updates.item.{}", line.name))
            .name(line.title.as_str())
            .value(line.to.as_str())
        })
        .surface(Part::Sunk)
}

/// The parts of the system have no icon of their own name.
fn icon_of(line: &Line) -> &str {
    match line.name.as_str() {
        "openssl" | "openssh" | "cryptsetup" => "lock",
        "mesa" => "display",
        "pipewire" | "wireplumber" => "audacity",
        "networkmanager" | "wpa_supplicant" => "wifi",
        "bluez" => "bluetooth",
        "ffmpeg" => "video",
        "linux" | "systemd" | "glibc" | "linux-firmware" => "computer",
        "sudo" => "person",
        "tailscale" | "curl" => "network",
        "xwayland" => "window",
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
    let undo = window.can_undo.then(|| button("updates.undo", "Undo"));
    // The words are pieces of one line, because one of them is a link.
    row([
        text("If you don't like it, the version before is in")
            .soft()
            .rigid(),
        gap(4.0),
        row([rich("", RichText::new().link("History"))])
            .id("updates.history")
            .name("History")
            .as_link()
            .rigid(),
        text(".").soft().rigid(),
        spacer(),
    ]
    .into_iter()
    .chain(undo.map(|undo| undo.margins(0.0, 9.0, 0.0, 0.0)))
    .chain([button(id, name).enabled(window.can_main).on_return()]))
    .paddings(11.0, 24.0, 11.0, 11.0)
    .rigid()
}
