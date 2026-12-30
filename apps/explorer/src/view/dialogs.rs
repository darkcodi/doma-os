//! Questions, messages, and how far a copy is.

use super::window::{Extra, app_icon};
use crate::disk::transfer::{Question, Side};
use crate::home::name_of;
use crate::model::{
    Alert, COMPUTER, Explorer, Include, Locked, OpenWith, Right, Show, Unlock, Window, Work,
    WorkKind,
};
use crate::words::{self, Now};
use doma_permission_windows::words as rights;
use doma_toolkit::*;

/// The programs in **Open With**.
pub const OPENERS: &str = "open-with.list";
/// How wide progress is.
pub const PROGRESS: f32 = 360.0;

/// The app in the small window behind **Add…** on the tab **Apps**.
pub const RIGHT_APP: &str = "right.app";

/// The button that `Return` uses while a field has the keyboard.
pub fn main_button(field: &str) -> &'static str {
    match field {
        "unlock.password" => "unlock.open",
        "properties.name" => "properties.ok",
        _ => "",
    }
}

pub fn window(files: &Explorer, window: &Window, extra: &Extra, cx: &ViewCx) -> View {
    match &window.what {
        Show::OpenWith(question) => open_with(question, extra, cx),
        Show::Right(question) => right(question, cx),
        Show::Pick(pick) => pick.picker.view(pick.apps.as_deref(), cx),
        Show::Alert(alert) => message(alert, cx),
        Show::Include(include) => include_view(include, cx),
        Show::Unlock(unlock) => unlock_view(unlock, cx),
        Show::Properties(properties) => {
            super::properties::sheet(files, &window.key, properties, extra, cx)
        }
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

/// A message box. The words are one sentence and, below it, what else there is to know.
fn message(alert: &Alert, cx: &ViewCx) -> View {
    // What goes on stands first, and what leaves everything as it is stands last.
    let buttons = alert.buttons.iter().rev().map(|one| {
        button(one.id.as_str(), one.text.as_str())
            .when(one.main, View::on_return)
            .when(one.main, View::first_focus)
    });
    let view = boxed(alert.icon, "alert", &alert.text, &alert.more, buttons, cx);
    // Such as the one with the picture of the Trash.
    let asks = (alert.buttons.len() > 1).then_some("question");
    View {
        sound: view.sound.or(asks),
        ..view
    }
}

/// `<id>.text`, `<id>.more` and buttons in the middle. Each line of `more` is a paragraph of its own: `<id>.more.1` …
fn boxed(
    icon: &str,
    id: &str,
    text: &str,
    more: &str,
    buttons: impl IntoIterator<Item = View>,
    cx: &ViewCx,
) -> View {
    let mut words = vec![paragraph(text).id(format!("{id}.text"))];
    for (at, line) in more.lines().enumerate() {
        let id = match at {
            0 => format!("{id}.more"),
            at => format!("{id}.more.{at}"),
        };
        let above = if at == 0 {
            cx.look().size.message.second
        } else {
            2.0
        };
        words.push(paragraph(line).id(id).margins(above, 0.0, 0.0, 0.0));
    }
    with_buttons(icon, words, buttons, cx)
}

/// An icon, anything beside it, and buttons in the middle below.
fn with_buttons(
    icon: &str,
    content: impl IntoIterator<Item = View>,
    buttons: impl IntoIterator<Item = View>,
    cx: &ViewCx,
) -> View {
    let least = cx.look().size.message.buttons;
    let buttons = buttons.into_iter().map(|one| one.min_width(least));
    in_the_middle(dialog(icon, content, buttons))
}

fn include_view(include: &Include, _: &ViewCx) -> View {
    let mut parts = Vec::new();
    for (at, hint) in include.hints().iter().enumerate() {
        parts.push(paragraph(hint.as_str()).id(format!("include.hint.{at}")));
    }
    parts.push(column([
        check_box("include.encrypted", "Encrypt contents", include.encrypted),
        note("Nobody else can read it, also not in your repository.").margins(0.0, 0.0, 0.0, 19.0),
    ]));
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
    dialog(
        "git",
        [column(parts).gap(8.0)],
        [
            button("include.confirm", "Include")
                .on_return()
                .first_focus(),
            button("include.cancel", "Cancel").on_escape(),
        ],
    )
}

/// Which app opens these files. As in Windows 2000: the words, one list of all programs, a tick for always.
fn open_with(question: &OpenWith, extra: &Extra, cx: &ViewCx) -> View {
    let those = question.those();
    let words = format!("Choose the program you want to use to open {those}.");
    let hint = "If it isn't in the list, look for one in Software.";
    let words = column([
        paragraph(words).id("open-with.text"),
        paragraph(hint).margins(4.0, 0.0, 0.0, 0.0),
    ]);
    let selection = Selection::maybe(question.chosen);
    let list = List::new(OPENERS, question.apps.len())
        .name("Programs")
        .selection(&selection)
        .typing()
        .show(cx, |at| {
            let app = &question.apps[at];
            row([
                app_icon(&app.icon, 16.0, extra.pictures),
                item_name(app.name.as_str()).grow(),
            ])
            .gap(4.0)
            .paddings(0.0, 0.0, 0.0, 2.0)
            .id(format!("open-with.app.{}", app.id))
            .name(app.name.as_str())
        })
        .bar_when_needed()
        .first_focus();
    let always = "Always use this program to open these files";
    column([
        row([icon("programs", 32.0), words.grow()])
            .gap(12.0)
            .align(Align::Start),
        row([list.grow()])
            .align(Align::Stretch)
            .surface(Part::Sunk)
            .height(180.0)
            .margins(12.0, 0.0, 10.0, 0.0),
        check_box("open-with.always", always, question.always).disabled(!question.can_be_always()),
        gap(14.0),
        buttons([
            button("open-with.software", "Software…"),
            spacer(),
            button("open-with.ok", "OK")
                .on_return()
                .disabled(question.chosen.is_none()),
            button("open-with.cancel", "Cancel").on_escape(),
        ]),
    ])
    .padding(12.0)
}

/// What an app may do with the folder of a sheet.
fn right(question: &Right, cx: &ViewCx) -> View {
    let app = match (&question.changes, question.apps.first()) {
        (Some(_), Some((_, name))) => label("right.name", name.as_str()).cut_middle(),
        _ => {
            let names = question.apps.iter().map(|(_, name)| name.as_str());
            drop_down(RIGHT_APP, question.chosen, names)
                .unchosen("Choose an app")
                .width(Len::Part(1.0))
        }
    };
    let mays = rights::mays(true).iter().enumerate().map(|(at, may)| {
        let id = format!("right.answer.{at}");
        radio(id, rights::may(*may), at == question.answer)
    });
    let mays = radios("right.answer", "May", mays).gap(4.0);
    let problem = question.problem.as_deref();
    let problem = problem.map(|why| paragraph(why).id("right.problem").ink(Paint::Warn));
    let foot = row([
        spacer(),
        button("right.ok", "OK")
            .on_return()
            .enabled(question.chosen.is_some()),
        button("right.cancel", "Cancel").on_escape(),
    ])
    .gap(cx.look().size.button.between)
    .rigid();
    let lines = form([
        line("App:", app),
        line(text("May:").align_self(Align::Start), mays),
    ])
    .label_width(Track::Fit);
    column([lines].into_iter().chain(problem).chain([foot]))
        .gap(12.0)
        .padding(12.0)
}

fn unlock_view(unlock: &Unlock, _: &ViewCx) -> View {
    let problem = unlock.problem.clone().unwrap_or_default();
    dialog(
        "key",
        [
            paragraph(match unlock.what {
                Locked::Drive(_) => {
                    format!(
                        "{} is encrypted. Type its password to open it.",
                        unlock.title
                    )
                }
                Locked::Archive { .. } => {
                    format!(
                        "{} has a password. Type it to extract the files.",
                        unlock.title
                    )
                }
            })
            .id("unlock.text"),
            password_field("unlock.password", unlock.password.reveal())
                .name("Password")
                .first_focus()
                .margins(8.0, 0.0, 0.0, 0.0),
            field_note("unlock.problem", problem),
        ],
        [
            button("unlock.open", "OK")
                .on_return()
                .disabled(unlock.password.is_empty() || unlock.busy),
            button("unlock.cancel", "Cancel").on_escape(),
        ],
    )
}

/// The sheet of paper on its way. It moves with the work and never by itself.
fn on_its_way(work: &Work) -> View {
    let to = match work.kind {
        WorkKind::Trash => "trash",
        WorkKind::Erase => "delete",
        WorkKind::Send => work.device.icon,
        WorkKind::Copy | WorkKind::Move | WorkKind::Extract => "folder",
        WorkKind::Compress => "archive",
    };
    let from = match work.kind {
        WorkKind::Extract => "archive",
        _ => "folder-open",
    };
    const WAY: f32 = 236.0;
    let at = 34.0 + (WAY - 100.0) * f32::from(work.percent().min(100)) / 100.0;
    stack([
        icon(from, 32.0).at(0.0, 4.0),
        icon(to, 32.0).at(WAY - 32.0, 4.0),
        icon("file", 32.0).at(at.round(), 0.0),
    ])
    .size(WAY, 38.0)
}

fn progress(work: &Work, _: &ViewCx) -> View {
    let name = match work.kind {
        WorkKind::Trash => "Moving to the Trash",
        WorkKind::Erase => "Erasing",
        WorkKind::Copy => "Copying",
        WorkKind::Move => "Moving",
        WorkKind::Send => "Sending",
        WorkKind::Extract => "Extracting",
        WorkKind::Compress => "Compressing",
    };
    column([
        row([on_its_way(work)]).margins(0.0, 0.0, 6.0, 0.0),
        label("work.doing", work.doing()).cut_middle(),
        label("work.amount", work.amount()).soft(),
        row([
            doma_toolkit::progress("work.progress", name, f64::from(work.percent()) / 100.0).grow(),
            button("work.stop", "Cancel")
                .on_escape()
                .disabled(work.stopping),
        ])
        .gap(8.0)
        .margins(4.0, 0.0, 0.0, 0.0),
    ])
    .gap(2.0)
    .paddings(11.0, 12.0, 12.0, 12.0)
}

/// Two files that were changed this many seconds apart may be the same: some drives only know every other second.
const SAME_TIME: i64 = 2;

fn question(work: &Work, cx: &ViewCx) -> View {
    let now = Now(cx.now().clone());
    let doing = match work.kind {
        WorkKind::Copy => "copied",
        // They ask nothing on their way.
        WorkKind::Extract | WorkKind::Compress => "read",
        WorkKind::Move | WorkKind::Trash => "moved",
        WorkKind::Send => "sent",
        WorkKind::Erase => "erased",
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
                .map_or_else(|| COMPUTER.into(), crate::home::shown);
            let both = new.folder && old.folder;
            let bold = format!(
                "There is a {}{name} in {place} already.",
                if both { "folder " } else { "" }
            );
            let side = |side: &Side| match side.folder {
                true => format!("a folder, {}", now.whole_in_sentence(side.changed)),
                false => format!(
                    "{}, {}",
                    words::size(side.size),
                    now.whole_in_sentence(side.changed)
                ),
            };
            // In words and in bold: that is what somebody has to know here. Of folders, the time says little.
            let line = |what: &str, own: &Side, other: &Side| {
                let newer = !both && own.changed - other.changed > SAME_TIME;
                let is = if newer { " is newer" } else { "" };
                (format!("{what}{is}: {}.", side(own)), newer)
            };
            let after = match both {
                true => {
                    "Merging puts everything into one folder, and asks again where names are taken."
                }
                false => "If you replace it, the one there goes to the Trash.",
            };
            let more = vec![
                line("The one there", old, new),
                line("The one you bring", new, old),
                (after.to_owned(), false),
            ];
            let first = match both {
                true => button("question.merge", "Merge").on_return().first_focus(),
                false => button("question.replace", "Replace")
                    .on_return()
                    .first_focus(),
            };
            let buttons = vec![
                first,
                button("question.keep-both", "Keep both"),
                button("question.skip", "Skip"),
            ];
            (bold, more, buttons)
        }
        Some(Question::Stuck { path, why }) => (
            format!("{} can't be {doing}.", name_of(path)),
            vec![(capital(why), false)],
            vec![
                button("question.try-again", "Try again")
                    .on_return()
                    .first_focus(),
                button("question.skip", "Skip"),
            ],
        ),
        None => (String::new(), Vec::new(), Vec::new()),
    };
    let mut parts = vec![paragraph(bold).id("question.text")];
    for (at, (line, strong)) in more.iter().enumerate() {
        parts.push(
            paragraph(line.as_str())
                .when(*strong, |line| line.text(Type::Strong))
                .id(format!("question.more.{at}"))
                .margins(if at == 0 { 8.0 } else { 2.0 }, 0.0, 0.0, 0.0),
        );
    }
    if work.several {
        parts.push(
            check_box(
                "question.for-all",
                "Do the same for all others",
                work.for_all,
            )
            .margins(8.0, 0.0, 0.0, 0.0),
        );
    }
    let stop = button("question.stop", "Cancel").on_escape();
    let view = dialog(
        "question",
        parts,
        buttons
            .into_iter()
            .map(|one| one.min_width(75.0))
            .chain([stop]),
    );
    in_the_middle(view)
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
