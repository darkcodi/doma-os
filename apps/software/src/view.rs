//! What Software looks like. Reads the model and decides nothing.

use crate::app::Software;
use crate::model::{Button, Detail, DialogView, Going, Row, TrialView};
use crate::parts;
use crate::pictures::Source;
use doma_toolkit::{
    Align, Fit, Kit, Len, List, Look, Menu, MenuItem, Paint, Part, RichText, Selection, Track,
    Type, View, ViewCx, WindowSpec, button, check_box, column, grid, icon, image, label, menu_bar,
    paragraph, row, scroll, search_field, spacer, text,
};
use std::path::PathBuf;

pub const MAIN: &str = "software";
pub const QUESTION: &str = "question";
pub const SEARCH: &str = "software.search";
pub const LIST: &str = "software.apps";
/// Around everything, for the keys that lead through the list.
pub const KEYS: &str = "software.window";
/// More than nixpkgs says about nearly all of its packages.
const ABOUT: usize = 280;
/// So many changes are named before **Activate**.
const CHANGES: usize = 6;
/// Lower than this, a window has no room for the picture of an app.
const ROOM_FOR_PICTURE: f32 = 420.0;
/// The size of the window with its frame, and the height of the picture, as in `design/apps.js`. The look file still has the
/// numbers from before the last change of the design.
const OPEN: [f32; 2] = [716.0, 500.0];
const PICTURE: f32 = 170.0;

/// The computer of a tick box: `install.computer.desktop`.
pub fn computer_of(id: &str) -> Option<&str> {
    id.strip_prefix("install.computer.")
        .or_else(|| id.strip_prefix("remove.computer."))
}

pub fn windows(software: &Software) -> Vec<WindowSpec> {
    let look = Look::built_in();
    let main = WindowSpec::framed(MAIN, "Software", OPEN).min_size(560.0, 340.0);
    let question = software.model.dialog().map(|dialog| match dialog.confirm {
        "Install" => WindowSpec::dialog(QUESTION, dialog.title, MAIN, install_size(look).0),
        _ => WindowSpec::alert(QUESTION, dialog.title, MAIN),
    });
    std::iter::once(main).chain(question).collect()
}

pub fn view(software: &Software, window: &str, cx: &ViewCx) -> View {
    if window == QUESTION {
        return software
            .model
            .dialog()
            .map_or_else(View::new, |dialog| question(&dialog, cx));
    }
    let sizes = &cx.look().size.software;
    let model = &software.model;
    let show = |id: &str, text: &str, on: bool| MenuItem::new(id, text).checked(on);
    let menus = menu_bar([
        Menu::new(
            "software.menu.file",
            "File",
            [MenuItem::new("software.close", "Close").keys("Alt+W")],
        ),
        Menu::new(
            "software.menu.show",
            "Show",
            [
                show(
                    "software.show.everything",
                    "Everything",
                    !model.only_installed(),
                ),
                show(
                    "software.show.installed",
                    "Installed",
                    model.only_installed(),
                ),
            ],
        ),
        Menu::window("software"),
    ]);
    let search = row([
        search_field(SEARCH, model.query())
            .hint("Find an app")
            .first_focus()
            .width(sizes.field),
        label("software.hint", model.hint())
            .soft()
            .margins(0.0, 0.0, 0.0, 6.0)
            .grow(),
    ])
    .gap(10.0)
    .padding(9.0)
    .paddings(9.0, 10.0, 9.0, 10.0)
    .rigid();
    let service = model.service_trouble().map(|trouble| {
        parts::trouble_bar(
            "software.service",
            trouble,
            "software.try-again",
            "Try again",
        )
    });
    let content = row([
        list(software, cx)
            .width(sizes.list)
            .margins(1.0, 1.0, 1.0, 1.0)
            .share(0.0)
            .rigid(),
        match model.detail() {
            Some(detail) => self::detail(software, &detail, cx),
            None => View::new(),
        }
        .grow(),
    ])
    .align(Align::Stretch)
    .gap(sizes.between)
    .paddings(0.0, 10.0, 10.0, 10.0)
    .grow();
    let all = column([menus].into_iter().chain(service).chain([search, content]));
    parts::walk(KEYS, "Software", all)
}

fn list(software: &Software, cx: &ViewCx) -> View {
    let model = &software.model;
    if let Some(nothing) = model.nothing() {
        let words = label("software.nothing", nothing).wrapped().soft();
        let again = model
            .shelf_failed()
            .then(|| row([button("software.read-again", "Try again")]));
        return column([words].into_iter().chain(again))
            .gap(9.0)
            .padding(14.0)
            .surface(Part::Sunk);
    }
    let sizes = &cx.look().size.software;
    List::new(LIST, model.count())
        .name("Apps")
        .selection(&Selection::maybe(model.selected()))
        .row_height(sizes.row)
        .rows_like(Part::RowTall)
        .show(cx, |at| match model.row(at) {
            Some(app) => line(software, &app, cx),
            None => View::new(),
        })
        .surface(Part::Sunk)
}

/// The icon that the look has for an app, or its own, or a box as for any app.
fn app_icon(software: &Software, name: &str, file: Option<&PathBuf>, size: f32) -> View {
    let known = parts::known(name, "app");
    let own = file.filter(|_| known != name);
    match own.and_then(|file| software.pictures.get(Source::File(file.clone()))) {
        Some(picture) => image(picture, Fit::Whole).size(size, size).rigid(),
        None => icon(known, size),
    }
}

fn line(software: &Software, app: &Row, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.software;
    row([
        app_icon(
            software,
            &app.icon,
            app.icon_file.as_ref(),
            cx.look().size.icon,
        ),
        column([
            text(app.title.as_str()).strong(),
            text(app.summary.as_str()).soft().small(),
        ])
        .grow(),
        text(app.label.as_str())
            .soft()
            .small()
            .max_width(140.0)
            .rigid(),
    ])
    .gap(sizes.row_gap)
    .paddings(4.0, sizes.row_padding, 4.0, sizes.row_padding)
    .id(format!("software.app.{}", app.name))
    .name(app.title.as_str())
    .value(app.label.as_str())
}

fn detail(software: &Software, detail: &Detail, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.software;
    let app = &detail.app;
    let heading = row([
        app_icon(
            software,
            app.icon(),
            app.icon_file.as_ref(),
            sizes.detail_icon,
        ),
        column([
            label("software.title", app.title.as_str()).text(Type::Title),
            text(detail.summary.as_str()).soft(),
        ])
        .grow(),
    ])
    .gap(12.0)
    .rigid();
    let choice = |id: &str, name: &str, state: Option<Button>| {
        state.map(|state| {
            button(id, name)
                .enabled(state.enabled)
                .when(state.default, View::on_return)
        })
    };
    let buttons = row([
        choice("software.try", "Try", Some(detail.try_it)),
        choice(
            "software.install",
            "Install",
            detail.install.filter(|_| detail.remove.is_none()),
        ),
        choice("software.remove", "Remove", detail.remove),
        // For the computers that don't have it yet.
        choice(
            "software.install",
            "Install",
            detail.install.filter(|_| detail.remove.is_some()),
        ),
        choice("software.open", "Open", detail.open),
    ]
    .into_iter()
    .flatten())
    .gap(8.0)
    .line_gap(8.0)
    .wrap()
    .margins(2.0, 0.0, 2.0, 0.0)
    .rigid();
    let trouble = detail.trouble.as_ref().map(|trouble| {
        label("software.trouble", trouble.as_str())
            .wrapped()
            .ink(Paint::No)
    });
    let going = detail.going.as_ref().map(|going| self::going(going, cx));
    let trial = detail.trial.as_ref().map(|trial| self::trial(trial, cx));
    // What is going on is more important than a picture, and needs its place.
    let busy = trouble.is_some() || going.is_some() || trial.is_some();
    let room = !busy && cx.window_size().1 >= ROOM_FOR_PICTURE;
    let shot = Source::at_work(&app.name)
        .filter(|_| room)
        .and_then(|source| software.pictures.get(source))
        .map(|picture| {
            let picture = image(picture, Fit::Fill)
                .name(format!("{} at work", app.title))
                .grow();
            column([picture])
                .surface(Part::Picture)
                .height(PICTURE)
                // It gives way to a long text.
                .min_height(PICTURE / 2.0)
                .share(0.0)
        });
    // Why a build failed needs the room of what everybody knows.
    let failed = matches!(detail.going, Some(Going::Failed { .. }));
    let about = app
        .about
        .as_ref()
        .filter(|_| !failed)
        .map(|about| paragraph(parts::shorten(about, ABOUT)).rigid());
    let facts = detail.facts.iter().flat_map(|(name, value)| {
        [
            text(*name).soft().text_right().align_self(Align::Start),
            label(
                format!("software.fact.{}", name.to_lowercase().replace(' ', "-")),
                value.as_str(),
            )
            .wrapped(),
        ]
    });
    let facts = grid([Track::Fit, Track::Share(1.0, Len::Px(0.0))], facts)
        .gap(12.0)
        .line_gap(3.0)
        .rigid();
    let hint = label(
        "software.try-hint",
        "Try runs it once and throws its settings away.",
    )
    .soft()
    .small()
    .rigid();
    let all = column(
        [heading, buttons]
            .into_iter()
            .chain(trouble)
            .chain(trial)
            .chain(going)
            .chain(shot)
            .chain(about)
            .chain([facts, spacer(), hint]),
    )
    .gap(sizes.detail_gap)
    .paddings(4.0, 10.0, 8.0, 2.0);
    // As it opens, everything fits. In a smaller window it has to scroll.
    let [_, height] = OPEN;
    if cx.window_size().1 + 10.0 < height {
        scroll("software.detail", all)
    } else {
        all.clip()
    }
}

/// From the profile into the running system, step by step.
fn going(going: &Going, _: &ViewCx) -> View {
    let section = |children: Vec<View>| {
        column(children)
            .gap(6.0)
            .surface(Part::Section)
            .paddings(9.0, 0.0, 0.0, 0.0)
            .id("software.going")
            .role(Kit::Group)
            .name("What is going on")
            .rigid()
    };
    let state = |text: &str, value: &str| label("software.state", text).value(value);
    match going {
        Going::Working { text, percent } => section(vec![
            row([
                state(text, "working").grow(),
                parts::percent("software.progress", text, *percent),
            ])
            .gap(8.0),
        ]),
        Going::Waiting => section(vec![
            row([
                state("Not active yet", "waiting").grow(),
                button("software.build", "Build").on_return(),
            ])
            .gap(8.0),
        ]),
        Going::Built { changes, restart } => {
            let mut lines = vec![text("Not active yet").strong()];
            lines.extend(
                changes
                    .iter()
                    .take(CHANGES)
                    .map(|change| text(change.as_str())),
            );
            if changes.len() > CHANGES {
                lines.push(
                    text(format!(
                        "and {} more in Your changes",
                        changes.len() - CHANGES
                    ))
                    .soft(),
                );
            }
            lines.extend(
                restart
                    .as_ref()
                    .map(|restart| label("software.needs-restart", restart.as_str()).wrapped()),
            );
            lines.push(
                row([
                    state("Built.", "built").ink(Paint::Yes).grow(),
                    button("software.activate", "Activate").on_return(),
                ])
                .gap(8.0),
            );
            section(lines)
        }
        Going::Failed { text: reason, log } => {
            let mut lines = vec![
                state(reason, "failed").wrapped().ink(Paint::No),
                row([
                    spacer(),
                    button("software.undo", "Undo"),
                    button("software.retry", "Retry").on_return(),
                ])
                .gap(8.0),
            ];
            // The end of a log says what went wrong.
            let log = log.as_deref().unwrap_or_default().trim_end();
            let from = log.lines().count().saturating_sub(4);
            let last = log
                .lines()
                .skip(from)
                .map(|line| text(line).text(Type::Mono).soft());
            if !log.is_empty() {
                lines.push(
                    column(last)
                        .id("software.log")
                        .role(Kit::Log)
                        .name("The end of the build"),
                );
            }
            section(lines)
        }
        Going::Note(note) => section(vec![state(note, "note").wrapped().soft()]),
    }
}

fn trial(trial: &TrialView, _: &ViewCx) -> View {
    let words = label("software.trial", trial.text.as_str())
        .value(if trial.can_cancel { "starting" } else { "open" })
        .wrapped();
    let cancel = trial.can_cancel.then(|| {
        row([
            parts::percent("software.trial.progress", &trial.text, trial.percent).grow(),
            button("software.try.cancel", "Cancel"),
        ])
        .gap(8.0)
    });
    column([words].into_iter().chain(cancel)).gap(6.0).rigid()
}

fn question(dialog: &DialogView, cx: &ViewCx) -> View {
    let install = dialog.confirm == "Install";
    let prefix = if install {
        "install.computer"
    } else {
        "remove.computer"
    };
    let ticks = dialog.computers.iter().map(|tick| {
        let words = RichText::new()
            .plain(&tick.computer)
            .soft(&format!("\u{2002}{}", tick.note));
        check_box(format!("{prefix}.{}", tick.computer), words, tick.on)
            .name(tick.computer.as_str())
            .disabled(tick.fixed)
    });
    let ticks = (!dialog.computers.is_empty()).then(|| column(ticks).margins(8.0, 0.0, 0.0, 0.0));
    let more = dialog.more.iter().enumerate().map(|(at, more)| {
        paragraph(more.as_str())
            .soft()
            .margins(if at == 0 { 7.0 } else { 3.0 }, 0.0, 0.0, 0.0)
    });
    let (cancel, confirm) = match dialog.confirm {
        "Install" => ("install.cancel", "install.confirm"),
        "Remove" => ("alert.cancel", "alert.remove"),
        _ => ("alert.cancel", "alert.keep-this-version"),
    };
    let heading = label("alert.question", dialog.heading.as_str())
        .wrapped()
        .strong();
    doma_toolkit::dialog(
        parts::known(&dialog.icon, "app"),
        [heading].into_iter().chain(ticks).chain(more),
        [
            button(cancel, "Cancel").on_escape(),
            button(confirm, dialog.confirm)
                .enabled(dialog.can_confirm)
                .on_return(),
        ],
    )
    .when(install, |view| view.min_height(install_size(cx.look()).1))
    .name(dialog.heading.as_str())
    .role(Kit::AlertDialog)
}

/// The size of the question which computers get an app, without its frame.
fn install_size(look: &Look) -> (f32, f32) {
    let window = &look.size.window;
    let frame = 2.0 * (window.border + window.frame + window.well);
    let [width, height] = look.size.open.install;
    (width - frame, height - frame)
}
