//! What Software looks like. Reads the model and decides nothing.

use crate::app::Software;
use crate::model::{Button, Detail, DialogView, Going, Row, TrialView};
use crate::parts;
use crate::pictures::Source;
use doma_toolkit::{
    Align, Fit, Icon, Justify, Kit, Len, List, Look, Menu, MenuItem, Paint, Part, RichText,
    Selection, Type, View, ViewCx, WindowSpec, alert, button, check_box, column, form, icon_as,
    image, item_name, label, menu_bar, paragraph, row, scroll, search_field, separator, spacer,
    tabs, text,
};
use std::path::PathBuf;

pub const MAIN: &str = "software";
pub const QUESTION: &str = "question";
pub const SEARCH: &str = "software.search";
/// Everything, or only what is installed.
pub const TABS: &str = "software.tabs";
pub const LIST: &str = "software.apps";
/// Around everything, for the keys that lead through the list.
pub const KEYS: &str = "software.window";
/// More than nixpkgs says about nearly all of its packages.
const ABOUT: usize = 280;
/// So many changes are named before **Activate**.
const CHANGES: usize = 6;
/// Lower than this, a window has no room for the picture of an app.
const ROOM_FOR_PICTURE: f32 = 440.0;

/// The computer of a tick box: `install.computer.desktop`.
pub fn computer_of(id: &str) -> Option<&str> {
    id.strip_prefix("install.computer.")
        .or_else(|| id.strip_prefix("remove.computer."))
}

pub fn windows(software: &Software) -> Vec<WindowSpec> {
    let open = &Look::built_in().size.open;
    let [width, height] = open.software;
    let main = WindowSpec::new(MAIN, "Software", width, height).min_size(560.0, 340.0);
    let question = software.model.dialog().map(|dialog| match dialog.confirm {
        "Install" => WindowSpec::dialog(QUESTION, dialog.title, MAIN, open.install[0]),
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
    let only_installed = model.only_installed();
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
                MenuItem::new("software.show.everything", "Everything").chosen(!only_installed),
                MenuItem::new("software.show.installed", "Installed").chosen(only_installed),
            ],
        ),
        Menu::help("software"),
    ]);
    let service = model.service_trouble().map(|trouble| {
        parts::trouble_bar(
            "software.service",
            trouble,
            "software.try-again",
            "Try again",
        )
        .margins(0.0, 0.0, 8.0, 0.0)
    });
    let search = row([
        text("Find an app").rigid(),
        search_field(SEARCH, model.query())
            .name("Find an app")
            .first_focus()
            .width(sizes.field),
        label("software.hint", model.hint()).text_right().grow(),
    ])
    .gap(8.0)
    .margins(0.0, 0.0, 11.0, 0.0)
    .rigid();
    let page = row([
        list(software, cx).width(sizes.list).share(0.0).rigid(),
        match model.detail() {
            Some(detail) => self::detail(software, &detail, cx),
            None => View::new(),
        }
        .grow(),
    ])
    .align(Align::Stretch)
    .gap(sizes.between);
    let pages = tabs(
        TABS,
        usize::from(only_installed),
        ["Everything", "Installed"],
        page,
    );
    let content = column(service.into_iter().chain([search, pages]))
        .paddings(7.0, 8.0, 8.0, 8.0)
        .grow();
    parts::walk(KEYS, "Software", column([menus, content]))
}

fn list(software: &Software, cx: &ViewCx) -> View {
    let model = &software.model;
    if let Some(nothing) = model.nothing() {
        let words = label("software.nothing", nothing).wrapped();
        let again = model
            .shelf_failed()
            .then(|| row([button("software.read-again", "Try again")]));
        return column([words].into_iter().chain(again))
            .gap(12.0)
            .padding(10.0)
            .surface(Part::Sunk);
    }
    List::new(LIST, model.count())
        .name("Apps")
        .selection(&Selection::maybe(model.selected()))
        .row_height(cx.look().size.software.row)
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
        None => icon_as(Icon {
            name: known.into(),
            size,
            temporary: false,
            dims: true,
        }),
    }
}

fn line(software: &Software, app: &Row, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.software;
    let name = row([
        item_name(app.title.as_str())
            .margins(1.0, 0.0, 0.0, 0.0)
            .grow(),
        text(app.label.as_str())
            .text(Type::Body)
            .max_width(140.0)
            .rigid(),
    ])
    .align(Align::Start)
    .height(16.0)
    .gap(6.0);
    let what = text(app.summary.as_str())
        .text(Type::Body)
        .ink(Paint::Dark)
        .margins(0.0, 0.0, 0.0, 3.0);
    row([
        app_icon(
            software,
            &app.icon,
            app.icon_file.as_ref(),
            cx.look().size.icon,
        ),
        column([name, what]).grow(),
    ])
    .align(Align::Start)
    .gap(sizes.row_gap)
    .paddings(4.0, 8.0, 4.0, sizes.row_padding)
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
            text(detail.summary.as_str()),
        ])
        .margins(-1.0, 0.0, 0.0, 0.0)
        .grow(),
    ])
    .align(Align::Start)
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
    .gap(6.0)
    .line_gap(6.0)
    .wrap()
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
                .surface(Part::Sunk)
                .height(sizes.picture + 4.0)
                // It gives way to a long text.
                .min_height(sizes.picture / 2.0)
                .share(0.0)
        });
    // Why a build failed needs the room of what everybody knows.
    let failed = matches!(detail.going, Some(Going::Failed { .. }));
    let about = app
        .about
        .as_ref()
        .filter(|_| !failed)
        .map(|about| paragraph(parts::shorten(about, ABOUT)).rigid());
    let facts = form(detail.facts.iter().map(|(name, value)| {
        [
            text(*name).align_self(Align::Start),
            label(
                format!("software.fact.{}", name.to_lowercase().replace(' ', "-")),
                value.as_str(),
            )
            .wrapped(),
        ]
    }))
    .gap(0.0)
    .line_gap(2.0)
    .margins(-2.0, 0.0, 0.0, 0.0)
    .rigid();
    let hint = label(
        "software.try-hint",
        "Try runs it once and throws its settings away.",
    )
    .rigid();
    // As it opens, everything about most apps fits. A long text, or a smaller window, makes it scroll.
    let rest = std::iter::once(buttons)
        .chain(trouble)
        .chain(trial)
        .chain(going)
        .chain(shot)
        .chain(about)
        .chain([facts, spacer(), hint]);
    // All of it is directly in there, because the picture only gives way to what is beside it.
    // Another app begins at its top.
    scroll(format!("software.detail.{}", app.name), heading)
        .children(rest)
        .gap(sizes.detail_gap)
        .bar_when_needed()
}

/// From the profile into the running system, step by step.
fn going(going: &Going, _: &ViewCx) -> View {
    let section = |children: Vec<View>| {
        column(std::iter::once(separator()).chain(children))
            .gap(8.0)
            .id("software.going")
            .role(Kit::Group)
            .name("What is going on")
            .rigid()
    };
    let state = |text: &str, value: &str| label("software.state", text).value(value);
    match going {
        Going::Working { text, percent } => section(vec![
            row([
                // In a narrow window, the bar gives way and not the word. But Nix has names for what it gets that are
                // longer than any window.
                state(text, "working").max_width(Len::Part(0.75)).rigid(),
                parts::percent("software.progress", text, *percent).share(0.0),
            ])
            .justify(Justify::Between)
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
            let more = changes.len().saturating_sub(CHANGES);
            let more = (more > 0).then(|| text(format!("and {more} more in Your changes")));
            let what = changes.iter().take(CHANGES);
            let mut lines = vec![column(
                [text("Not active yet").strong()]
                    .into_iter()
                    .chain(what.map(|change| text(change.as_str())))
                    .chain(more),
            )];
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
                    button("software.undo", "Undo"),
                    button("software.retry", "Retry").on_return(),
                ])
                .justify(Justify::End)
                .gap(8.0)
                .line_gap(6.0)
                .wrap(),
            ];
            // The end of a log says what went wrong.
            let log = log.as_deref().unwrap_or_default().trim_end();
            let from = log.lines().count().saturating_sub(4);
            let last = log
                .lines()
                .skip(from)
                .map(|line| text(line).text(Type::Mono));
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
        Going::Note(note) => section(vec![state(note, "note").wrapped()]),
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

fn question(dialog: &DialogView, _: &ViewCx) -> View {
    let prefix = if dialog.confirm == "Install" {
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
    let ticks = column(ticks).gap(4.0).margins(10.0, 0.0, 0.0, 0.0);
    let more = dialog
        .more
        .iter()
        .map(|more| paragraph(more.as_str()).margins(8.0, 0.0, 0.0, 0.0));
    let (cancel, confirm) = match dialog.confirm {
        "Install" => ("install.cancel", "install.confirm"),
        "Remove" => ("alert.cancel", "alert.remove"),
        _ => ("alert.cancel", "alert.keep-this-version"),
    };
    let buttons = [
        button(confirm, dialog.confirm)
            .enabled(dialog.can_confirm)
            .on_return(),
        button(cancel, "Cancel").on_escape(),
    ];
    let picture = parts::known(&dialog.icon, "app");
    if dialog.computers.is_empty() {
        let more = dialog.more.join(" ");
        return alert("alert", picture, dialog.heading.as_str(), more, buttons);
    }
    let heading = label("alert.question", dialog.heading.as_str()).wrapped();
    doma_toolkit::dialog(picture, [heading, ticks].into_iter().chain(more), buttons)
        .name(dialog.heading.as_str())
        .role(Kit::AlertDialog)
}
