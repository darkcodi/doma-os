//! The source, what has changed and the work in progress stay together in Doma Update.

use crate::app::UpdatesApp;
use crate::model::{Button, Line, Link, Phase, Sign, Window, progress_lines};
use crate::source::Presentation;
use doma_bus::types::FolderPreview;
use doma_changes::parts::alert_view;
use doma_software::parts;
use doma_toolkit::{
    Align, Column, Columns, List, Look, Paint, Part, Selection, Type, View, ViewCx, WindowSpec,
    button, column, group, icon, label, link, paragraph, progress, row, scroll, spacer, status_bar,
    text,
};

pub const MAIN: &str = "updates";
pub const QUESTION: &str = "question";
/// About a restart.
pub const ALERT: &str = "alert";
pub const LIST: &str = "updates.list";
pub const COMPARISON: &str = "updates.comparison";

pub fn windows(app: &UpdatesApp) -> Vec<WindowSpec> {
    let [width, height] = Look::built_in().size.open.updates;
    let main = WindowSpec::new(MAIN, "Doma Update", width, height).min_size(510.0, 380.0);
    let question = app
        .model
        .question()
        .map(|_| WindowSpec::alert(QUESTION, "Keep this version?", MAIN));
    let alert = app
        .model
        .alert()
        .map(|alert| WindowSpec::alert(ALERT, alert.title.as_str(), MAIN));
    std::iter::once(main).chain(question).chain(alert).collect()
}

pub fn view(app: &UpdatesApp, window: &str, cx: &ViewCx) -> View {
    match window {
        QUESTION => {
            return app
                .model
                .question()
                .map_or_else(View::new, |version| parts::keep_version(version, true));
        }
        ALERT => return app.model.alert().map_or_else(View::new, alert_view),
        _ => {}
    }
    let state = app.model.window(cx.now());
    let source = app.source.presentation();
    let picker = app.source.contents(cx);
    let picking = picker.is_some();
    let enabled = (state.can_look || source.editing) && source.can_edit && !picking;
    let fields = app.source.fields(enabled, cx);
    let summary = source.folder.as_ref().map(comparison);
    let origin = group(
        "updates.source",
        "Where updates come from",
        [fields].into_iter().chain(summary),
    )
    .gap(10.0);
    let content = picker.unwrap_or_else(|| changes(app, &state, &source, cx));
    let mut body = vec![
        head(&state, &source, picking),
        origin,
        content.min_height(0.0).grow(),
    ];
    if !picking {
        if let Some(words) = &source.warning {
            body.push(
                row([
                    icon("warning", cx.look().size.icon_small),
                    paragraph(words.as_str()).grow(),
                ])
                .gap(7.0)
                .paddings(6.0, 8.0, 6.0, 8.0)
                .surface(Part::Warning)
                .rigid(),
            );
        }
        if let Some(meter) = meter(&state, &source) {
            body.push(meter);
        }
    }
    body.push(foot(&state, &source, picking));
    column([
        column(body).gap(10.0).padding(14.0).min_height(0.0).grow(),
        status(&state, &source),
    ])
}

fn working(window: &Window) -> bool {
    matches!(window.phase, Phase::Downloading | Phase::Installing)
}

fn sentence(at: usize, words: &str) -> View {
    let id = match at {
        0 => "updates.under".into(),
        _ => format!("updates.under.{at}"),
    };
    label(id, words).wrapped()
}

fn head(window: &Window, source: &Presentation, picking: bool) -> View {
    let sign = match (source.editing, window.sign) {
        (true, _) | (_, Sign::Doma) => "updates",
        (_, Sign::Good) => "ok",
        (_, Sign::Restart) => "restart",
        (_, Sign::Warning) => "warning",
        (_, Sign::Error) => "error",
    };
    let title = if source.editing {
        &source.title
    } else {
        &window.title
    };
    let mut lines = vec![label("updates.title", title.as_str()).text(Type::Heading)];
    if source.editing {
        lines.push(sentence(0, &source.under));
    } else if working(window) {
        let note = match window.phase {
            Phase::Downloading => "You can keep working while Doma downloads the update.",
            _ if window.title == "Building Doma" => {
                "Doma will activate the update when the build finishes."
            }
            _ => "Your windows stay open while Doma installs the update.",
        };
        lines.push(paragraph(note));
    } else {
        lines.extend(
            window
                .under
                .iter()
                .enumerate()
                .map(|(at, words)| sentence(at, words)),
        );
        if let Some(to) = window.link {
            let (id, words) = match to {
                Link::Compile => ("updates.compile", "Compile it on this computer"),
                Link::Storage => ("updates.storage", "See what takes up the disk"),
            };
            lines.push(link(id, words));
        }
    }
    let retry = !source.editing && window.buttons.contains(&Button::LookAgain);
    let check = button(
        if retry {
            "updates.look-again"
        } else {
            "updates.check"
        },
        "Check now",
    )
    .enabled(
        !picking
            && !source.checking
            && if source.editing {
                source.can_check
            } else {
                window.can_look
            },
    )
    .when(retry, |view| view.on_return().first_focus());
    row([icon(sign, 40.0), column(lines).gap(1.0).grow(), check])
        .gap(11.0)
        .rigid()
}

fn short(commit: &str) -> &str {
    commit.get(..8).unwrap_or(commit)
}

fn comparison(folder: &FolderPreview) -> View {
    let hash = |id, title, commit: Option<&str>, edits| {
        let words = commit.map_or("Unknown", short);
        let hash = label(id, words).strong().tooltip(commit.unwrap_or(words));
        let note = (edits == Some(true)).then(|| text("+ edits").soft());
        row([text(title), hash].into_iter().chain(note)).gap(6.0)
    };
    let behind = match folder.behind {
        Some(0) => "Same commit".to_string(),
        Some(1) => "1 commit behind".to_string(),
        Some(n) => format!("{n} commits behind"),
        None => "Count unavailable".to_string(),
    };
    row([
        hash(
            "updates.current",
            "Current commit",
            folder.current.as_deref(),
            folder.current_edits,
        ),
        spacer(),
        hash(
            "updates.latest",
            "Latest commit",
            folder.latest.as_deref(),
            folder.edits,
        ),
        spacer(),
        label("updates.behind", behind).strong().ink(Paint::Select),
    ])
    .gap(5.0)
    .wrap()
}

/// An existing update and a proposed source both use the same space for work in progress.
fn meter(window: &Window, source: &Presentation) -> Option<View> {
    let (amount, words) = if source.editing {
        let job = source.job.as_ref()?;
        let amount = match job.percent {
            None if job.text.starts_with("Downloading")
                || job.text.starts_with("Compiling Doma") =>
            {
                None
            }
            percent => Some(percent),
        };
        (amount, progress_lines(&job.text))
    } else if working(window) {
        let words = window
            .under
            .iter()
            .take(2)
            .filter(|text| text.as_str() != crate::model::CLOSE_DURING_WORK)
            .cloned()
            .collect();
        (window.progress, words)
    } else {
        (window.progress, Vec::new())
    };
    let mut content = Vec::new();
    if let Some(first) = words.first() {
        let amount = |at, text: &str| {
            let id = match (source.editing, at) {
                (true, _) => format!("updates.work.{at}"),
                (false, 0) => String::from("updates.under"),
                (false, _) => format!("updates.under.{at}"),
            };
            label(id, text).tooltip(text)
        };
        let left = amount(0, first).strong();
        let right = words.get(1).map(|other| amount(1, other).soft());
        content.push(row([left, spacer()].into_iter().chain(right)).gap(8.0));
    }
    if let Some(percent) = amount {
        let part = percent.map(|percent| f64::from(percent) / 100.0);
        content.push(progress("updates.progress", "Progress", part));
    }
    (!content.is_empty()).then(|| column(content).gap(6.0).rigid())
}

fn foot(window: &Window, source: &Presentation, picking: bool) -> View {
    let mut buttons = Vec::new();
    let mut note = None;
    let close = || button("updates.close", "Close").on_escape();
    if picking {
        buttons.push(close());
    } else if source.editing {
        if let Some((id, title)) = source.action {
            let primary = button(id, title).enabled(source.can_act);
            buttons.push(primary.when(id != "updates.stop", |v| v.on_return()));
        }
        if source.cancel {
            buttons.push(button("updates.source.cancel", "Cancel").on_escape());
        } else {
            buttons.push(close());
        }
        if source.job.is_some() {
            note = Some(crate::model::CLOSE_DURING_WORK);
        } else if source.can_act
            && source.action.is_some_and(|(id, _)| {
                matches!(id, "updates.source.activate" | "updates.source.use")
            })
        {
            note = Some("A restart may be needed.");
        }
    } else {
        for own in &window.buttons {
            let (id, words) = button_of(*own);
            let view = button(id, words);
            buttons.push(match own {
                Button::Stop => view.enabled(window.can_stop),
                Button::Undo => view,
                Button::Later => view.on_escape(),
                Button::Close => view.on_return().on_escape(),
                Button::LookAgain => continue,
                _ => view.on_return().first_focus(),
            });
        }
        if !window
            .buttons
            .iter()
            .any(|b| matches!(b, Button::Close | Button::Later))
        {
            buttons.push(close());
        }
        if working(window) {
            note = Some(crate::model::CLOSE_DURING_WORK);
        }
    }
    let left = note.map_or_else(spacer, |note| paragraph(note).grow());
    row([left].into_iter().chain(buttons)).gap(7.0).rigid()
}

fn status(window: &Window, source: &Presentation) -> View {
    let checked = label("updates.looked", window.looked.as_str());
    let origin = match source
        .folder
        .as_ref()
        .and_then(|folder| folder.server.as_deref())
    {
        Some(server) => format!("Build server  •  {server}"),
        None if source.folder_selected => "Folder".into(),
        None if source.editing => String::new(),
        None => window.origin.clone(),
    };
    let origin = (!origin.is_empty()).then(|| {
        label("updates.location", origin.as_str())
            .tooltip(origin)
            .width(198.0)
    });
    status_bar([checked].into_iter().chain(origin)).rigid()
}
/// The ID and the words of a button.
pub fn button_of(button: Button) -> (&'static str, &'static str) {
    match button {
        Button::Install => ("updates.install", "Install"),
        Button::Stop => ("updates.stop", "Stop"),
        Button::Finish => ("updates.finish", "Finish"),
        Button::TryAgain => ("updates.retry", "Try again"),
        Button::LookAgain => ("updates.look-again", "Look again"),
        Button::AskAgain => ("updates.try-again", "Try again"),
        Button::Undo => ("updates.undo", "Undo"),
        Button::Restart => ("updates.restart", "Restart now"),
        Button::Later => ("updates.later", "Later"),
        Button::Close => ("updates.close", "Close"),
    }
}

pub fn columns() -> Columns {
    Columns::new([
        Column::new("commit", "Commit", 88.0).unsorted(),
        Column::growing("subject", "Changes", 120.0).unsorted(),
    ])
}

fn changes(app: &UpdatesApp, window: &Window, source: &Presentation, cx: &ViewCx) -> View {
    let folder = source.folder.as_ref();
    let news = window
        .news
        .as_ref()
        .filter(|_| !source.editing && !source.folder_selected);
    let packages = !source.editing && !window.rows.is_empty();
    let has_details = packages || folder.is_some_and(|folder| folder.file_count > 0);
    let details = has_details && app.model.has_details();
    let title = match (details, folder) {
        (true, _) => "Update details",
        (false, Some(_)) => "What’s new in Doma",
        _ => news.map_or("What’s new in Doma", |news| &news.title),
    };
    let mut header = vec![label("updates.news.title", title).strong().grow()];
    if news.is_some_and(|news| news.has_page) {
        header.push(link("updates.news", "Read all"));
    }
    if has_details {
        let caption = if details {
            "Back to summary"
        } else {
            "View details"
        };
        header.push(link("updates.details", caption).expanded(details));
    }
    let mut body = vec![row(header).gap(12.0).rigid()];
    if source.folder_selected
        && !source.changes.is_empty()
        && folder.is_some_and(|f| f.file_count > 0 || !f.commits.is_empty())
    {
        let lines = source.changes.iter().map(|words| paragraph(words.as_str()));
        body.push(
            scroll("updates.also", column(lines))
                .bar_when_needed()
                .max_height(48.0),
        );
    }
    if details {
        if let Some(folder) = folder.filter(|folder| folder.file_count > 0) {
            body.push(files(app, folder, cx));
        }
        if packages {
            body.push(packages_list(app, &window.rows, cx));
        }
        if !source.editing && window.phase != Phase::Unfinished {
            body.push(
                row([
                    icon("info", cx.look().size.icon_small),
                    text("You can return to the previous version in"),
                    link("updates.history", "History"),
                ])
                .gap(5.0)
                .rigid(),
            );
        }
    } else if let Some(folder) = folder.filter(|folder| !folder.commits.is_empty()) {
        body.push(commits(app, folder, cx));
    } else if let Some(folder) = folder.filter(|folder| folder.file_count > 0) {
        body.push(files(app, folder, cx));
    } else {
        let mut lines = Vec::new();
        if source.editing {
            lines.extend(source.changes.iter().map(|s| paragraph(s.as_str())));
        } else if let Some(news) = news {
            lines.extend(news.lines.iter().map(|s| {
                row([text("•"), paragraph(s.as_str()).grow()])
                    .gap(6.0)
                    .align(Align::Start)
            }));
            if let Some(more) = &news.more {
                lines.push(text(more.as_str()).soft());
            }
        } else if !source.folder_selected || !window.rows.is_empty() {
            lines.extend(window.rows.iter().map(|item| {
                row([
                    text(item.title.as_str()).strong(),
                    text(item.versions.as_str()).soft(),
                ])
                .gap(10.0)
            }));
        }
        if lines.is_empty() {
            let hint = match (source.editing, window.phase) {
                (true, _) if source.checking => "Checking this source…",
                (true, _) => "Check this source to see what would change.",
                (_, Phase::Nothing | Phase::Done) => "No updates are waiting.",
                (_, Phase::Starting | Phase::Looking) => "Checking for updates…",
                _ => "No changes to show.",
            };
            lines.push(text(hint).soft());
        }
        body.push(
            scroll("updates.summary", column(lines).gap(4.0).padding(7.0))
                .bar_when_needed()
                .surface(Part::Sunk),
        );
    }
    column(body).gap(5.0)
}

fn commits(app: &UpdatesApp, folder: &FolderPreview, cx: &ViewCx) -> View {
    let commits = &folder.commits;
    let columns = app.columns.fit(cx, COMPARISON);
    let mut list = vec![
        List::new(COMPARISON, commits.len())
            .name("New commits")
            .columns(&columns)
            .selection(&Selection::maybe(app.comparison))
            .show(cx, |at| {
                let commit = &commits[at];
                columns
                    .row(
                        cx,
                        [text(short(&commit.commit)), text(commit.title.as_str())],
                    )
                    .id(format!("updates.commit.{at}"))
                    .name(commit.title.as_str())
                    .value(commit.commit.as_str())
                    .tooltip(format!("{}  {}", commit.commit, commit.title))
            })
            .bar_when_needed()
            .surface(Part::Sunk),
    ];
    if let Some(n) = folder.behind.filter(|&n| n > commits.len() as u64) {
        list.push(
            text(format!(
                "Showing the latest {} of {n} commits.",
                commits.len()
            ))
            .soft(),
        );
    }
    column(list).min_height(0.0).grow()
}

fn files(app: &UpdatesApp, folder: &FolderPreview, cx: &ViewCx) -> View {
    let count = folder.file_count;
    let paths = &folder.files;
    let title = match count {
        1 => "1 changed file".into(),
        n if n > paths.len() as u64 => format!("Showing {} of {n} changed files", paths.len()),
        n => format!("{n} changed files"),
    };
    let columns = Columns::new([Column::growing("file", title, 100.0).unsorted()]);
    List::new(COMPARISON, paths.len())
        .name("Changed files")
        .columns(&columns)
        .selection(&Selection::maybe(app.comparison))
        .show(cx, |at| {
            let path = paths[at].as_str();
            columns
                .row(cx, [text(path)])
                .id(format!("updates.file.{at}"))
                .name(path)
                .tooltip(path)
        })
        .bar_when_needed()
        .surface(Part::Sunk)
}

fn packages_list(app: &UpdatesApp, rows: &[Line], cx: &ViewCx) -> View {
    List::new(LIST, rows.len())
        .name("Updates")
        .row_height(38.0)
        .selection(&Selection::maybe(app.model.selected()))
        .show(cx, |at| line(&rows[at], app.model.selected() == Some(at)))
        .bar_when_needed()
        .surface(Part::Sunk)
}
fn line(line: &Line, selected: bool) -> View {
    let (ink, soft) = match selected {
        true => (Paint::SelectInk, Paint::SelectInkSoft),
        false => (Paint::Ink, Paint::InkSoft),
    };
    let first = row([
        text(line.title.as_str()).strong().ink(ink).rigid(),
        text(line.versions.as_str()).ink(ink).grow(),
        text(line.size.as_str()).ink(ink).rigid(),
    ])
    .gap(6.0);
    row([
        icon(parts::known(icon_of(line), "archive"), 16.0),
        column([first, text(line.about.as_str()).ink(soft)]).grow(),
    ])
    .align(Align::Start)
    .gap(6.0)
    .paddings(2.0, 8.0, 1.0, 6.0)
    .id(format!("updates.item.{}", line.name))
    .name(line.title.as_str())
    .value(line.versions.as_str())
    .tooltip(line.about.as_str())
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
        "linux" | "linux_latest" | "systemd" | "glibc" | "linux-firmware" => "computer",
        "sudo" => "key",
        "tailscale" | "curl" => "web",
        "xwayland" => "app",
        name => name,
    }
}
