//! Questions, messages, progress and Properties. All with the strip on the left that BeOS had.

use super::folder::{icon_of, peg};
use crate::disk::transfer::Question;
use crate::home::name_of;
use crate::model::{
    Alert, Earlier, Explorer, Include, Properties, Rename, Show, Unlock, Window, Work, WorkKind,
};
use crate::rules::{Lasting, Repo};
use crate::words::{self, Now};
use doma_toolkit::*;

/// How wide Properties and progress are.
pub const PROPERTIES: f32 = 360.0;
pub const PROGRESS: f32 = 380.0;

/// The button that `Return` uses while a field has the keyboard.
pub fn main_button(field: &str) -> &'static str {
    match field {
        "rename.name" => "rename.confirm",
        "unlock.password" => "unlock.open",
        _ => "",
    }
}

pub fn window(files: &Explorer, window: &Window, cx: &ViewCx) -> View {
    match &window.what {
        Show::Alert(alert) => message(alert, cx),
        Show::Rename(rename) => rename_view(files, rename, cx),
        Show::Include(include) => include_view(include, cx),
        Show::Earlier(earlier) => earlier_view(earlier, cx),
        Show::Unlock(unlock) => unlock_view(unlock, cx),
        Show::Properties(properties) => properties_view(files, properties, cx),
        Show::Progress(work) => files
            .works()
            .get(work)
            .map(|work| progress(work, cx))
            .unwrap_or_default(),
        Show::Question(work) => files
            .works()
            .get(work)
            .map(|work| question(work, cx))
            .unwrap_or_default(),
        _ => View::new(),
    }
}

/// The strip on the left with an icon on its edge, and the rest beside it.
fn with_strip(icon_name: &str, temporary: bool, body: View, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.alert;
    let [top, right, bottom, left] = sizes.body;
    row([
        View::new()
            .surface(Part::AlertStrip)
            .width(sizes.strip)
            .rigid(),
        body.paddings(top, right, bottom, left).grow(),
        icon_as(Icon {
            name: icon_name.into(),
            size: cx.look().size.icon,
            temporary,
            dims: false,
        })
        .at(sizes.icon_left, sizes.icon_top),
    ])
    .align(Align::Stretch)
}

/// Buttons at the lower right.
fn foot(buttons: impl IntoIterator<Item = View>, cx: &ViewCx) -> View {
    row([spacer()].into_iter().chain(buttons))
        .gap(cx.look().size.button.between)
        .rigid()
}

/// What is left of a height in the design without the frame around the window.
fn least(height: f32, cx: &ViewCx) -> f32 {
    let window = &cx.look().size.window;
    height - 2.0 * (window.border + window.frame + window.well)
}

fn sentence_view(id: &str, bold: &str) -> View {
    label(id, bold).strong().wrapped()
}

fn message(alert: &Alert, cx: &ViewCx) -> View {
    let mut words = vec![sentence_view("alert.text", &alert.text)];
    for (at, line) in alert.more.lines().enumerate() {
        words.push(
            label(
                format!(
                    "alert.more{}",
                    if at == 0 {
                        String::new()
                    } else {
                        format!(".{at}")
                    }
                ),
                line,
            )
            .soft()
            .wrapped()
            .margins(if at == 0 { 7.0 } else { 3.0 }, 0.0, 0.0, 0.0),
        );
    }
    let buttons = alert.buttons.iter().map(|one| {
        button(one.id.as_str(), one.text.as_str())
            .when(one.main, View::on_return)
            .when(one.main, View::first_focus)
    });
    let body = column([
        column(words).grow(),
        foot(buttons, cx).margins(14.0, 0.0, 0.0, 0.0),
    ])
    .min_height(least(cx.look().size.alert.height, cx));
    with_strip(alert.icon, false, body, cx)
}

fn rename_view(files: &Explorer, rename: &Rename, cx: &ViewCx) -> View {
    let (kind, temporary) = files.kind_of(&rename.path);
    let problem = files.name_problem(rename);
    let body = column([
        text_field("rename.name", rename.name.as_str())
            .name("Name")
            .select(0..stem_end(&rename.path))
            .invalid(!problem.is_empty())
            .first_focus(),
        field_note("rename.problem", problem),
        spacer(),
        foot(
            [
                button("rename.cancel", "Cancel").on_escape(),
                button("rename.confirm", "Rename")
                    .on_return()
                    .enabled(files.can_rename(rename)),
            ],
            cx,
        ),
    ]);
    with_strip(icon_of(kind), temporary, body, cx)
}

/// Only what comes before the ending is selected, so that typing keeps `.txt`.
fn stem_end(path: &std::path::Path) -> usize {
    crate::kinds::stem(&name_of(path)).0.len()
}

fn include_view(include: &Include, cx: &ViewCx) -> View {
    let mut parts = Vec::new();
    if !include.computers.is_empty() {
        parts.push(text("On which computers?").strong());
        let computers = include.computers.iter().map(|computer| {
            let name = RichText::new().plain(computer.name.as_str());
            let words = match computer.this {
                true => name.soft("  This one"),
                false => name,
            };
            let id = format!("include.computer.{}", computer.name);
            check_box(id, words, computer.ticked).name(computer.name.as_str())
        });
        parts.push(column(computers).paddings(1.0, 0.0, 2.0, 0.0));
        parts.push(separator());
    }
    for (at, hint) in include.hints().iter().enumerate() {
        parts.push(label(format!("include.hint.{at}"), hint.as_str()).wrapped());
    }
    parts.push(check_box(
        "include.encrypted",
        "Encrypted: only your own computers can read it",
        include.encrypted,
    ));
    let inside = include.found_inside().len();
    if inside > 0 && !include.encrypted {
        let words = match inside {
            1 => "Encrypt that one file".to_string(),
            _ => format!("Encrypt these {inside} files"),
        };
        parts.push(check_box(
            "include.encrypt-found",
            words.as_str(),
            include.encrypt_found,
        ));
    }
    parts.push(spacer());
    parts.push(foot(
        [
            button("include.cancel", "Cancel").on_escape(),
            button("include.confirm", "Include")
                .on_return()
                .first_focus()
                .enabled(include.is_ready()),
        ],
        cx,
    ));
    let height = cx.look().size.open.include[1];
    let body = column(parts).gap(7.0).min_height(least(height, cx));
    with_strip("git", false, body, cx)
}

fn earlier_view(earlier: &Earlier, cx: &ViewCx) -> View {
    let now = Now(cx.now().clone());
    let versions = match &earlier.versions {
        Some(Ok(versions)) => versions.as_slice(),
        _ => &[],
    };
    let list = List::new("earlier.list", versions.len())
        .name("Earlier versions")
        .selection(&Selection::maybe(
            (!versions.is_empty()).then_some(earlier.selected),
        ))
        .show(cx, |at| {
            let version = &versions[at];
            let time = version
                .time
                .parse()
                .map(|time| now.moment(time))
                .unwrap_or_default();
            let sizes = &cx.look().size.list;
            row([
                text(time).text(Type::Number).width(96.0).rigid(),
                text(version.message.as_str()).grow(),
                text(version.computer.as_str()).soft().rigid(),
            ])
            .gap(sizes.gap)
            .paddings(0.0, sizes.item_padding, 0.0, sizes.item_padding)
            .id(format!("earlier.version.{at}"))
            .name(version.message.as_str())
        })
        .surface(Part::Sunk)
        .first_focus();
    let words = match &earlier.versions {
        None => "Looking for earlier versions",
        Some(Err(why)) => why.as_str(),
        Some(Ok(versions)) if versions.is_empty() => {
            "There is no earlier version yet. The first one comes with your next commit."
        }
        Some(Ok(_)) => "",
    };
    let list = if words.is_empty() {
        list
    } else {
        stack([
            list,
            row([label("earlier.note", words).soft().wrapped().grow()]).padding(8.0),
        ])
        .grow()
    };
    let about = match earlier.unsaved {
        Some(true) => {
            "The file you have now has changes that aren't committed, so the older one gets a name of its own beside it."
        }
        Some(false) => {
            "Bringing one back replaces the file you have now. The one you have now stays in History."
        }
        None => {
            "If the file you have now has changes that aren't committed, the older one gets a name of its own beside it."
        }
    };
    column([
        list,
        label("earlier.about", about).soft().wrapped().rigid(),
        foot(
            [
                button("earlier.cancel", "Cancel").on_escape(),
                button("earlier.restore", "Bring this one back")
                    .on_return()
                    .disabled(versions.is_empty() || earlier.busy),
            ],
            cx,
        ),
    ])
    .gap(10.0)
    .paddings(12.0, 14.0, 12.0, 14.0)
}

fn unlock_view(unlock: &Unlock, cx: &ViewCx) -> View {
    let body = column([
        sentence_view("unlock.text", &format!("{} is encrypted.", unlock.title)),
        password_field("unlock.password", unlock.password.reveal())
            .hint("Password")
            .first_focus()
            .margins(7.0, 0.0, 0.0, 0.0),
        label("unlock.problem", unlock.problem.clone().unwrap_or_default())
            .ink(Paint::Warn)
            .text(Type::Small)
            .wrapped()
            .margins(4.0, 0.0, 0.0, 0.0),
        spacer(),
        foot(
            [
                button("unlock.cancel", "Cancel").on_escape(),
                button("unlock.open", "Open")
                    .on_return()
                    .disabled(unlock.password.is_empty() || unlock.busy),
            ],
            cx,
        ),
    ])
    .min_height(least(cx.look().size.alert.height, cx));
    with_strip("drive", false, body, cx)
}

fn progress(work: &Work, cx: &ViewCx) -> View {
    let body = column([
        label("work.doing", work.doing()).cut_middle(),
        doma_toolkit::progress(
            "work.progress",
            "Copying",
            f64::from(work.percent()) / 100.0,
        )
        .margins(7.0, 1.0, 7.0, 1.0),
        label("work.amount", work.amount()).soft().text(Type::Small),
        foot(
            [button("work.stop", "Stop")
                .on_escape()
                .disabled(work.stopping)],
            cx,
        )
        .margins(12.0, 0.0, 0.0, 0.0),
    ]);
    let icon = match work.kind {
        WorkKind::Trash => "trash",
        WorkKind::Copy | WorkKind::Move => "folder",
    };
    with_strip(icon, false, body, cx)
}

fn question(work: &Work, cx: &ViewCx) -> View {
    let now = Now(cx.now().clone());
    let doing = match work.kind {
        WorkKind::Copy => "copied",
        WorkKind::Move | WorkKind::Trash => "moved",
    };
    let (bold, more, buttons) = match &work.question {
        Some(Question::Taken {
            name,
            into,
            new,
            old,
        }) => {
            let place = into
                .file_name()
                .map_or_else(|| "Doma".into(), crate::home::shown);
            let both = new.folder && old.folder;
            let bold = format!(
                "There is a {}{name} in {place} already.",
                if both { "folder " } else { "" }
            );
            let side = |side: &crate::disk::transfer::Side| match side.folder {
                true => format!("a folder, {}", now.day(side.changed)),
                false => format!("{}, {}", words::size(side.size), now.day(side.changed)),
            };
            let newer = if !both && old.changed > new.changed {
                " It is the newer one."
            } else {
                ""
            };
            let mut more = vec![
                format!("The one there: {}.{newer}", side(old)),
                format!("The one you bring: {}.", side(new)),
            ];
            more.push(match both {
                true => {
                    "Merging puts everything into one folder, and asks again where names are taken."
                        .into()
                }
                false => "If you replace it, the one there goes to the Trash.".to_string(),
            });
            let mut buttons = vec![
                button("question.skip", "Skip"),
                button("question.keep-both", "Keep both"),
            ];
            buttons.push(match both {
                true => button("question.merge", "Merge").on_return().first_focus(),
                false => button("question.replace", "Replace")
                    .on_return()
                    .first_focus(),
            });
            (bold, more, buttons)
        }
        Some(Question::Stuck { path, why }) => (
            format!("{} can't be {doing}.", name_of(path)),
            vec![capital(why)],
            vec![
                button("question.skip", "Skip"),
                button("question.try-again", "Try again")
                    .on_return()
                    .first_focus(),
            ],
        ),
        None => (String::new(), Vec::new(), Vec::new()),
    };
    let mut parts = vec![sentence_view("question.text", &bold)];
    for (at, line) in more.iter().enumerate() {
        parts.push(
            label(format!("question.more.{at}"), line.as_str())
                .soft()
                .wrapped()
                .margins(if at == 0 { 7.0 } else { 2.0 }, 0.0, 0.0, 0.0),
        );
    }
    if work.several {
        parts.push(
            check_box(
                "question.for-all",
                "Do the same for all others",
                work.for_all,
            )
            .margins(7.0, 0.0, 0.0, 0.0),
        );
    }
    parts.push(spacer());
    parts.push(
        foot(
            [button("question.stop", "Stop")].into_iter().chain(buttons),
            cx,
        )
        .margins(12.0, 0.0, 0.0, 0.0),
    );
    let body = column(parts).min_height(least(cx.look().size.alert.height, cx));
    with_strip("question", false, body, cx)
}

fn capital(why: &str) -> String {
    let mut letters = why.chars();
    let first = letters
        .next()
        .map(|letter| letter.to_uppercase().collect::<String>());
    format!(
        "{}{}.",
        first.unwrap_or_default(),
        letters.as_str().trim_end_matches('.')
    )
}

fn properties_view(files: &Explorer, properties: &Properties, cx: &ViewCx) -> View {
    let now = Now(cx.now().clone());
    let (lasting, repo) = files.state(&properties.path);
    let mut lines: Vec<(&str, &str, View)> = Vec::new();
    let plain = |words: String| text(words).wrapped();
    lines.push(("kind", "Kind", plain(properties.kind.words().into())));
    let folder = properties
        .path
        .parent()
        .map(|folder| files.home().whereabouts(folder));
    lines.push(("where", "Where", plain(folder.unwrap_or_default())));
    if let Some(link) = &properties.link {
        lines.push(("link", "Leads to", plain(link.display().to_string())));
    }
    let size = match &properties.facts {
        None => "…".to_string(),
        Some(facts) => {
            let mut words = words::size(facts.sum.bytes);
            if properties.folder {
                words = format!(
                    "{words}, {}",
                    words::counted(facts.sum.files, "file", "files")
                );
            }
            if facts.more {
                format!("{words} so far")
            } else {
                words
            }
        }
    };
    lines.push(("size", "Size", plain(size)));
    if properties.changed != 0 {
        lines.push(("changed", "Changed", plain(now.day(properties.changed))));
    }
    if let Some(app) = properties
        .facts
        .as_ref()
        .and_then(|facts| facts.opens_with.clone())
    {
        lines.push(("opens-with", "Opens with", plain(app)));
    }
    if !matches!(lasting, Lasting::Unknown | Lasting::Elsewhere) {
        let words = match &lasting {
            Lasting::Temporary => "Temporary, gone after the next restart".into(),
            lasting => lasting.words(),
        };
        let cell = row(peg(lasting.value(), false, cx))
            .child(text(words).grow())
            .gap(6.0);
        lines.push(("after-restart", "After restart", cell));
        let repo = match repo {
            Repo::No | Repo::LeftOut => "Not in your repo",
            repo => repo.words(),
        };
        lines.push(("repository", "Repository", plain(repo.into())));
    }
    let table = lines.into_iter().map(|(id, name, value)| {
        row([
            text(name).soft().width(88.0).rigid(),
            value.id(format!("properties.{id}")).grow(),
        ])
        .align(Align::Start)
        .rigid()
    });
    let mut parts = vec![
        sentence_view("properties.name", &properties.name()),
        column(table).gap(4.0).margins(8.0, 0.0, 0.0, 0.0),
    ];
    if let Some(facts) = properties
        .facts
        .as_ref()
        .filter(|facts| facts.own && !properties.folder)
    {
        parts.push(
            column([
                separator().margins(8.0, 0.0, 6.0, 0.0),
                check_box("properties.change", "Can be changed", facts.change),
                check_box("properties.run", "Can run as a program", facts.run),
            ])
            .rigid(),
        );
    }
    parts.push(
        foot(
            [button("properties.close", "Close")
                .on_return()
                .first_focus()],
            cx,
        )
        .margins(12.0, 0.0, 0.0, 0.0),
    );
    with_strip(
        icon_of(properties.kind),
        lasting.is_temporary(),
        column(parts),
        cx,
    )
}
