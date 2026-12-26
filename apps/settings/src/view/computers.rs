use super::parts;
use crate::desk::Desk;
use crate::page::{Cx, WINDOW};
use crate::pages::computers::{Computers, EXPOSED, Msg, RECOVERY, REMOVE, Recovery, Row};
use doma_bus::types::Exposed;
use doma_toolkit::{
    Align, Event, Icon, List, Part, Selection, Track, Type, Value, View, ViewCx, What, WindowSpec,
    alert, button, check_box, column, dialog, form, grid, group, icon_as, item_name, label,
    long_text, paragraph, row, spacer, text, text_field,
};
use zeroize::Zeroizing;

const LIST: &str = "settings.computers";
const NAME: &str = "settings.computer.name";
const TYPED: &str = "settings.recovery.typed";
const ROW: f32 = 40.0;
/// Room for this many computers, however much stands below.
const ALWAYS_SHOW: usize = 2;
const LEAST: f32 = ALWAYS_SHOW as f32 * ROW + 2.0;

pub fn view(page: &Computers, desk: &Desk, cx: &ViewCx) -> View {
    let rows = page.rows(desk);
    let selected = page.selected(desk);
    let at = rows.iter().position(|r| Some(&*r.name) == selected);
    let list = List::new(LIST, rows.len())
        .name("Computers")
        .selection(&Selection::maybe(at))
        .row_height(ROW)
        .show(cx, |at| line(&rows[at], cx))
        .surface(Part::Sunk)
        .min_height(LEAST)
        .bar_when_needed();
    let by_itself = page.gets_by_itself(desk).map(|on| {
        let words = "Get changes from my other computers by itself";
        check_box("settings.computer.auto-get", words, on)
            .enabled(desk.setup().is_some())
            .profile_key("changes.automatic")
            .rigid()
    });
    let note = page
        .note()
        .map(|note| parts::words("settings.computer.note", note).rigid());
    let notices = page.notices().iter().enumerate().map(|(at, notice)| {
        parts::warning(&format!("settings.computer.notice.{at}"), notice).rigid()
    });
    let foot = row([
        button("settings.computer.recovery-key", "Recovery key…").enabled(page.can_open_recovery()),
        spacer(),
        button("settings.computer.remove", "Remove from my computers…")
            .enabled(page.can_remove(desk)),
    ])
    .rigid();
    column(
        [list]
            .into_iter()
            .chain(asking(page, cx))
            .chain(waiting(page))
            .chain([about(page, desk, cx)])
            .chain(by_itself)
            .chain(notices)
            .chain(page.exposed().map(exposed))
            .chain(note)
            .chain([foot]),
    )
}

fn line(computer: &Row, cx: &ViewCx) -> View {
    let look = cx.look();
    let picture = Icon {
        name: if computer.laptop {
            "laptop"
        } else {
            "computer"
        }
        .into(),
        size: look.size.icon,
        temporary: false,
        dims: true,
    };
    let seen = (!computer.seen.is_empty()).then(|| {
        text(computer.seen.as_str())
            .soft()
            .margins(0.0, 0.0, 0.0, 3.0)
    });
    let words = [item_name(computer.name.as_str())].into_iter().chain(seen);
    row([
        icon_as(picture),
        column(words).grow(),
        text(computer.about.as_str())
            .soft()
            .max_width(180.0)
            .align_self(Align::Start)
            .rigid(),
    ])
    .gap(4.0)
    .paddings(4.0, 8.0, 4.0, 4.0)
    .id(format!("settings.computer.{}", computer.name))
    .name(computer.name.as_str())
    .value(computer.seen.as_str())
}

/// A computer that wants to be let in.
fn asking(page: &Computers, cx: &ViewCx) -> Option<View> {
    let asking = page.question()?;
    let busy = page.is_answering();
    let more = "Allow it if its screen shows the same code. It can then read your passwords and encrypted files too.";
    let answer = row([
        label("settings.computer.code", asking.code.as_str())
            .text(Type::Title)
            .value(asking.code.as_str()),
        spacer(),
        button("settings.computer.allow", "Allow").disabled(busy),
        button("settings.computer.decline", "Turn away").disabled(busy),
    ])
    .gap(cx.look().size.button.between)
    .margins(9.0, 0.0, 0.0, 0.0);
    Some(group(
        "settings.computer.asking",
        format!("{} asks to read your passwords", asking.computer),
        [parts::words("", more), answer],
    ))
}

/// A computer that is gone, with everything it could read.
fn exposed(gone: &Exposed) -> View {
    let what = match gone.secrets.len() {
        1 => "a password or encrypted file".into(),
        n => format!("{n} passwords and encrypted files"),
    };
    let words = format!(
        "{} is removed, but it could read {what}. If it was lost or stolen, change them.",
        gone.computer
    );
    row([
        parts::words("settings.computer.exposed", words).grow(),
        button("settings.computer.exposed.show", "Show them…").rigid(),
    ])
    .gap(8.0)
    .rigid()
}

fn all_exposed(gone: &Exposed) -> View {
    let list = long_text("settings.computer.exposed.list", gone.secrets.join("\n"))
        .height(150.0)
        .margins(9.0, 0.0, 0.0, 0.0);
    let words = format!("{} could read these:", gone.computer);
    dialog(
        "key",
        [parts::words("", words).strong(), list],
        [
            button("settings.computer.exposed.changed", "I have changed them"),
            button("settings.computer.exposed.close", "Close")
                .on_return()
                .on_escape(),
        ],
    )
}

/// This computer wants to be let in by another one.
fn waiting(page: &Computers) -> Option<View> {
    let code = page.waiting_with()?;
    let more = "Choose Allow in Settings on another of your computers. It shows this code too.";
    let code = label("settings.computer.own-code", code)
        .text(Type::Title)
        .value(code)
        .margins(9.0, 0.0, 0.0, 0.0);
    Some(group(
        "settings.computer.waiting",
        "This computer can't read your passwords yet",
        [parts::words("", more), code],
    ))
}

fn about(page: &Computers, desk: &Desk, cx: &ViewCx) -> View {
    let line_height = cx.look().size.control;
    let top = |view: View| view.min_height(line_height).align(Align::Center);
    let name = top(row([
        text_field(NAME, page.name(desk))
            .invalid(page.problem().is_some())
            .enabled(desk.setup().is_some())
            .width(170.0),
        button("settings.computer.rename", "Rename").enabled(desk.setup().is_some()),
    ]))
    .gap(8.0);
    let different = page.different(desk);
    let different = different
        .iter()
        .enumerate()
        .map(|(at, line)| parts::words(format!("settings.computer.different.{at}"), line.as_str()));
    // What is different can take several lines, and its label stands beside the first.
    let beside = (line_height - cx.look().text(Type::Body).line) / 2.0;
    let lines = form([
        doma_toolkit::line(text("Name").margins(beside, 0.0, 0.0, 0.0), name),
        doma_toolkit::line("Different here", column(different).grow()),
    ])
    .label_width(Track::Is(110.0.into()))
    .align(Align::Start);
    let problem = page.problem().map(|problem| {
        parts::warning("settings.computer.problem", problem).margins(8.0, 0.0, 0.0, 120.0)
    });
    group(
        "settings.computer.about",
        page.selected(desk).unwrap_or("This computer"),
        [lines].into_iter().chain(problem),
    )
}

pub fn event(page: &mut Computers, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
    match (event.id.as_str(), &event.what) {
        (LIST, What::Select(selection)) => {
            let rows = page.rows(desk);
            if let Some(row) = selection.single().and_then(|at| rows.get(at)) {
                page.select(&row.name);
            }
        }
        (NAME, What::Change(Value::Text(name))) => page.edit_name(name.as_str(), desk),
        (NAME, What::Submit) | ("settings.computer.rename", What::Activate) => {
            page.rename(desk, cx)
        }
        (NAME, What::Cancel) => {
            let now = page.selected(desk).unwrap_or_default().to_owned();
            page.edit_name(now, desk);
        }
        ("settings.computer.auto-get", What::Change(Value::Bool(_))) => {
            page.toggle_by_itself(desk, cx)
        }
        ("settings.computer.remove", What::Activate) => page.ask_to_remove(desk),
        ("settings.computer.remove.cancel", What::Activate) => page.dont_remove(),
        ("settings.computer.remove.confirm", What::Activate) => page.remove(cx),
        ("", What::Close) if event.window == REMOVE => page.dont_remove(),
        ("settings.computer.exposed.show", What::Activate) => page.list_exposed(true),
        ("settings.computer.exposed.close", What::Activate) => page.list_exposed(false),
        ("settings.computer.exposed.changed", What::Activate) => page.replaced(desk, cx),
        ("", What::Close) if event.window == EXPOSED => page.list_exposed(false),
        ("settings.computer.allow", What::Activate) => page.answer(true, desk, cx),
        ("settings.computer.decline", What::Activate) => page.answer(false, desk, cx),
        ("settings.computer.recovery-key", What::Activate) => page.open_recovery(),
        ("settings.recovery.cancel" | "settings.recovery.done", What::Activate) => {
            page.close_recovery()
        }
        ("", What::Close) if event.window == RECOVERY => page.close_recovery(),
        ("settings.recovery.back", What::Activate) => page.back(),
        ("settings.recovery.next", What::Activate) | (TYPED, What::Submit) => page.next(cx),
        (TYPED, What::Change(Value::Text(words))) => page.type_words(Zeroizing::new(words.clone())),
        _ => {}
    }
}

pub fn row_of(page: &Computers, list: &str, name: &str, desk: &Desk) -> Option<usize> {
    let rows = page.rows(desk);
    rows.iter()
        .position(|row| row.name == name)
        .filter(|_| list == LIST)
}

pub fn windows(page: &Computers) -> Vec<WindowSpec> {
    let remove = page
        .removing()
        .map(|name| WindowSpec::alert(REMOVE, format!("Remove {name}"), WINDOW));
    let recovery = page
        .recovery()
        .map(|_| WindowSpec::dialog(RECOVERY, "Recovery key", WINDOW, 520.0));
    let exposed = page
        .listing()
        .map(|_| WindowSpec::dialog(EXPOSED, "Passwords to change", WINDOW, 420.0));
    remove.into_iter().chain(recovery).chain(exposed).collect()
}

pub fn window_view(page: &Computers, window: &str) -> View {
    if window == EXPOSED {
        return page.listing().map_or_else(View::new, all_exposed);
    }
    match (window, page.removing(), page.recovery()) {
        (REMOVE, Some(name), _) => alert(
            "settings.computer.remove",
            "laptop",
            format!("Remove {name} from your computers?"),
            "It can no longer read your passwords and encrypted files. What is on it stays there.",
            [
                button("settings.computer.remove.confirm", "Remove"),
                button("settings.computer.remove.cancel", "Cancel")
                    .on_return()
                    .on_escape(),
            ],
        ),
        (RECOVERY, _, Some(step)) => recovery(step),
        _ => View::new(),
    }
}

fn recovery(step: &Recovery) -> View {
    let cancel = || button("settings.recovery.cancel", "Cancel").on_escape();
    let next = |words: &str| button("settings.recovery.next", words).on_return();
    let say = |words: &str| parts::words("settings.recovery.step", words).strong();
    let more = |words: &str| paragraph(words).soft().margins(7.0, 0.0, 0.0, 0.0);
    let wrong = |problem: &Option<String>| {
        problem.as_ref().map(|problem| {
            parts::warning("settings.recovery.problem", problem).margins(7.0, 0.0, 0.0, 0.0)
        })
    };
    let field = |typed: &str, problem: &Option<String>, busy: bool| {
        text_field(TYPED, typed)
            .hint("All 24 words, one after the other")
            .invalid(problem.is_some())
            .disabled(busy)
            .first_focus()
            .margins(9.0, 1.0, 0.0, 1.0)
    };
    match step {
        Recovery::Start { replaces } => {
            let again = replaces.then(|| {
                more("You have one already. A new one takes its place, and the old one opens nothing any more.")
            });
            let content = [
                say(
                    "This key opens your passwords and encrypted files when none of your computers can.",
                ),
                more(
                    "It is 24 words. Write them down and store them away from your devices. Doma doesn't keep them.",
                ),
            ];
            dialog(
                "key",
                content.into_iter().chain(again),
                [next("Make a new key"), cancel()],
            )
        }
        Recovery::Making => dialog(
            "key",
            [say("Making your key")],
            [next("Make a new key").disabled(true), cancel()],
        ),
        Recovery::Words { words } => dialog(
            "key",
            [say("Write these words down, in this order."), sheet(words)],
            [next("I have written them down"), cancel()],
        ),
        Recovery::Repeat {
            typed,
            problem,
            busy,
            ..
        } => {
            let content = [
                say("Now type them in, so that you know they are right."),
                field(typed, problem, *busy),
            ];
            dialog(
                "key",
                content.into_iter().chain(wrong(problem)),
                [
                    button("settings.recovery.back", "Show them again").disabled(*busy),
                    next("Save").enabled(!*busy && !typed.trim().is_empty()),
                    cancel(),
                ],
            )
        }
        Recovery::Use {
            typed,
            problem,
            busy,
        } => {
            let content = [
                say("Type in your recovery key, and this computer can read everything."),
                field(typed, problem, *busy),
            ];
            dialog(
                "key",
                content.into_iter().chain(wrong(problem)),
                [
                    next("Open").enabled(!*busy && !typed.trim().is_empty()),
                    cancel(),
                ],
            )
        }
        Recovery::Done => dialog(
            "key",
            [
                say("Done."),
                more("Store the words in a safe place, away from your computers."),
            ],
            [button("settings.recovery.done", "OK")
                .on_return()
                .on_escape()],
        ),
    }
}

/// The words with their numbers, in four columns.
fn sheet(words: &str) -> View {
    let words: Vec<&str> = words.split(' ').collect();
    let lines = words.len().div_ceil(4);
    let order = (0..lines).flat_map(|line| (0..4).map(move |column| column * lines + line));
    let cells = order.map(|at| {
        let number = text(format!("{}", at + 1))
            .soft()
            .small()
            .text_right()
            .width(18.0);
        let word = text(words.get(at).copied().unwrap_or_default());
        row([number, word.text(Type::Mono).grow()]).gap(6.0)
    });
    grid([Track::Share(1.0, 0.0.into()); 4], cells)
        .gap(8.0)
        .line_gap(4.0)
        .padding(9.0)
        .surface(Part::Sunk)
        .margins(9.0, 1.0, 0.0, 1.0)
}
