//! The windows, as in the design. System Properties is in [`crate::sheet`], and most of what is on its tabs is here.

use crate::fold::fold;
use crate::model::{
    About, Icon as LineIcon, Key, Line, Review, SourceDialog, SourceStep, UseState, lines,
};
use crate::sheet;
use crate::ui::{self, app_icon};
use crate::words::{address, plain, short_revision};
use doma_bus::types::JobState;
use doma_hardware::Machine;
use doma_toolkit::*;
use std::collections::HashMap;

/// The control IDs, all in one place. Those of the design come from there.
pub mod ids {
    pub const TRY_AGAIN: &str = "about.try-again";
    /// The tabs, and in front of the name of one.
    pub const TABS: &str = "about.tabs";
    pub const TAB: &str = "about.tab.";
    pub const CLOSE: &str = "about.close";
    pub const NEW_VERSION: &str = "about.new-version";
    pub const NAME: &str = "about.name";
    pub const RENAME: &str = "about.rename";
    pub const DEVICES: &str = "about.device-manager";
    pub const HISTORY: &str = "about.history";
    pub const RECOVERY_KEY: &str = "about.recovery-key";
    pub const EVENTS: &str = "about.event-viewer";

    pub const ADDRESS: &str = "source.address";
    pub const COMPUTER: &str = "source.computer.";
    pub const CANCEL: &str = "source.cancel";
    pub const GO: &str = "source.go";
    pub const ABOUT_WINDOW: &str = "about.window";
    pub const SOURCE_WINDOW: &str = "source.window";

    pub const USE_LINES: &str = "use.list";
    pub const USE_CANCEL: &str = "use.cancel";
    pub const USE_NOW: &str = "use.confirm";
    pub const USE_CHANGES: &str = "use.show-changes";
}

/// The keys of the windows.
pub mod windows {
    pub const ABOUT: &str = "about";
    pub const SOURCE: &str = "source";
    pub const USE: &str = "use-";
}

/// What the view shows besides the model.
#[derive(Default)]
pub struct Beside {
    pub machine: Option<Machine>,
    /// When the computer was started.
    pub started: Option<jiff::ZonedDateTime>,
    /// The row the keyboard is at in the list of a review.
    pub at: HashMap<Key, usize>,
}

/// From 0 to 100.
#[track_caller]
fn how_far(id: &str, percent: u8) -> View {
    progress(id, "How far it is", f64::from(percent) / 100.0)
}

pub fn all_windows(about: &About) -> Vec<WindowSpec> {
    let look = Look::built_in();
    let open = &look.size.open;
    let mut list = Vec::new();
    if about.is_about_open() {
        list.push(sheet::window());
    }
    for review in about.reviews() {
        let key = format!("{}{}", windows::USE, review.key);
        let title = "Restore your setup";
        list.push(WindowSpec::new(key, title, 500.0, 443.0).min_size(460.0, 360.0));
    }
    let parent = about.is_about_open().then_some(windows::ABOUT);
    if about.dialog().is_some() {
        let width = open.source[0];
        list.push(question_window(
            windows::SOURCE,
            "Restore your setup",
            parent,
            width,
        ));
    }
    list
}

/// A question in front of its window, or a window of its own if there is none.
fn question_window(key: &str, title: &str, parent: Option<&str>, width: f32) -> WindowSpec {
    match parent {
        Some(parent) => WindowSpec::dialog(key, title, parent, width),
        None => {
            let mut spec = WindowSpec::new(key, title, width, 0.0).min_size(0.0, 0.0);
            spec.size = Extent::FitHeight(width);
            spec.resizable = false;
            spec
        }
    }
}

// What runs

/// Why nobody knows what runs, or why something didn’t work.
pub fn trouble_line(about: &About) -> Option<View> {
    let trouble = about.trouble()?;
    let line = row([
        ui::trouble("about.trouble", &plain(&trouble.text)).grow(),
        button(ids::TRY_AGAIN, "Try again"),
    ]);
    Some(line.gap(10.0).rigid())
}

/// The running version of the profile.
pub fn profile_line(about: &About) -> View {
    let (message, revision) = about.profile();
    let message = label("about.profile", message.as_str()).tooltip(message);
    let revision = (!revision.is_empty()).then(|| {
        row([text(", "), label("about.profile-revision", revision)])
            .gap(0.0)
            .rigid()
    });
    row([message].into_iter().chain(revision)).gap(0.0)
}

// Restore your setup

pub fn source_view(dialog: &SourceDialog) -> View {
    let below = match &dialog.step {
        SourceStep::Typing => note("Nothing is changed yet."),
        SourceStep::Reading => label("source.status", "Reading it").soft().busy(true),
        SourceStep::Failed(failure) => ui::trouble("source.trouble", &plain(&failure.text)),
        SourceStep::Which { computers, chosen } => {
            let which = computers.iter().map(|name| {
                radio(
                    format!("{}{name}", ids::COMPUTER),
                    plain(name),
                    chosen.as_ref() == Some(name),
                )
            });
            column([
                text("It holds several computers. Which one do you want?"),
                radios("source.computers", "Which computer", which).margins(4.0, 0.0, 0.0, 0.0),
            ])
        }
    };
    let words = "Everything comes back from your private repository: apps, settings and the files in it. Add this \
                 computer’s SSH key to your Git host first. It is in Control Panel, under Git.";
    let above = row([
        icon("git", 32.0).rigid(),
        paragraph(words).align_self(Align::Center).grow(),
    ])
    .align(Align::Start)
    .gap(14.0);
    let field = text_field(ids::ADDRESS, dialog.address.as_str())
        .name("Address")
        .hint("git@example.org:me/doma.git")
        .first_focus()
        .grow();
    column([
        above,
        row([
            text("Address:").width(56.0).rigid(),
            column([field, below.margins(6.0, 0.0, 0.0, 0.0)]).grow(),
        ])
        .align(Align::Start)
        .margins(14.0, 0.0, 0.0, 0.0),
        spacer(),
        buttons([
            // The review comes next, and nothing changes before that.
            button(ids::GO, "Next").on_return().enabled(dialog.can_go()),
            button(ids::CANCEL, "Cancel").on_escape(),
        ])
        .margins(14.0, 0.0, 0.0, 0.0),
    ])
    .paddings(14.0, 12.0, 12.0, 12.0)
    .min_height(165.0)
    .name("Where is it?")
}

/// The page of a wizard that has only this one: what changes, and the click that does it.
pub fn use_view(review: &Review, beside: &Beside, cx: &ViewCx) -> View {
    let lines = lines(&review.opened, true);
    let at = beside.at.get(&review.key).copied();
    let (title, more) = match &review.state {
        UseState::Done {
            open_to_strangers: true,
            ..
        } => (
            "Your setup is back.",
            "Anybody can read that repository, so nothing gets pushed there. Enter the address of a private one in Control \
             Panel, under Git.",
        ),
        UseState::Done { needs_restart, .. } => (
            "Your setup is back.",
            match needs_restart {
                true => {
                    "A part of it starts with the next restart. Your recovery key opens passwords and encrypted files."
                }
                false => "Your recovery key opens passwords and encrypted files.",
            },
        ),
        _ => (
            "This brings your setup back.",
            "It comes from your repository, and this computer pushes to it from then on.",
        ),
    };
    let opened = &review.opened;
    let mut page = Vec::new();
    let from = plain(&address(&opened.source));
    let revision = opened.revision.as_deref().map(short_revision);
    let from = match revision.filter(|revision| !revision.is_empty()) {
        Some(revision) => format!("From {from}, {}", plain(revision)),
        None => format!("From {from}"),
    };
    page.push(
        label("use.source", from.as_str())
            .cut_middle()
            .tooltip(from),
    );
    page.push(lines_view(ids::USE_LINES, &lines, at, cx));
    match &review.state {
        UseState::Working(job) => {
            let words = job
                .as_ref()
                .map(|j| plain(&j.text))
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| "Getting ready".into());
            let waiting = job.as_ref().is_some_and(|j| j.state == JobState::Waiting);
            page.push(label("use.status", words).busy(!waiting));
            let percent = job.as_ref().and_then(|j| j.percent);
            page.extend(percent.map(|percent| how_far("use.progress", percent)));
        }
        UseState::Failed(failure) => {
            page.push(ui::trouble("use.trouble", &plain(&failure.text)));
        }
        _ => {}
    }
    let last = match &review.state {
        UseState::Done { .. } => vec![
            button(ids::USE_CHANGES, "Your changes"),
            button(ids::USE_CANCEL, "Close").on_return().on_escape(),
        ],
        UseState::Working(_) => vec![button(ids::USE_CANCEL, "Close").on_escape()],
        _ => vec![
            button(ids::USE_NOW, "Restore").enabled(review.can_confirm()),
            // The answer that does no harm is the one that `Return` gives.
            button(ids::USE_CANCEL, "Cancel").on_escape().on_return(),
        ],
    };
    wizard(banner("git", title, more), column(page).gap(8.0), last)
}

// What changes

fn line_icon(icon: &LineIcon) -> &str {
    use LineIcon as I;
    match icon {
        I::App(name) => app_icon(name),
        I::Shortcut => "shortcuts",
        I::Service => "services",
        I::Picture => "image",
        I::Folder => "folder",
        I::File => "file",
        I::Doma => "doma",
        I::Other => "settings",
    }
}

fn lines_view(id: &str, lines: &[Line], at: Option<usize>, cx: &ViewCx) -> View {
    let look = cx.look();
    let sizes = &look.size;
    // What is left for the words of a warning: without the edges of the window, the scroll bar, and the sign.
    let around = 2.0 * (12.0 + 2.0 + 5.0) + sizes.scroll.width + sizes.icon_small + 6.0;
    let room = cx.window_size().0 - around;
    let folded = |words: &str| fold(words, room, look.text(Type::Body).size);
    let heights = lines.iter().map(|line| match line {
        Line::Heading(_) => 22.0,
        Line::Sensitive { text, .. } => ui::remark_height(1 + folded(text).len()),
        _ => sizes.row,
    });
    let plain_row = |icon_name: &str, words: &str| {
        row([named(icon_name, words, false).grow()])
            .paddings(0.0, 5.0, 0.0, 2.0)
            .name(words)
            // Its end is cut off.
            .when(folded(words).len() > 1, |row| row.tooltip(words))
    };
    let list = ui::TallList {
        id,
        name: "What changes",
        heights: heights.collect(),
        at,
    };
    let list = list.show(cx, |n| {
        let view = match &lines[n] {
            Line::Heading(words) => row([text(*words).strong()])
                .align(Align::Center)
                .paddings(2.0, 5.0, 0.0, 5.0)
                .name(*words)
                .role(Kit::Heading),
            Line::Sensitive {
                text: words,
                meaning,
            } => {
                let lines = folded(words).into_iter().map(text);
                ui::remark("warning", lines.chain([text(*meaning).soft()]), None)
                    .surface(Part::Warning)
                    .name(words.as_str())
                    .value("sensitive")
            }
            Line::Difference { text, icon } => plain_row(line_icon(icon), text),
            Line::Same => plain_row("info", "Nothing is different."),
        };
        view.id(format!("{id}.{n}"))
    });
    list.surface(Part::Sunk)
}
