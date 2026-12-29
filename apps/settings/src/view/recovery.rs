//! The recovery key on the page Users and Passwords, and the window with its steps.

use super::parts;
use crate::pages::users::Users;
use crate::pages::users::recovery::Step;
use doma_toolkit::{
    Align, Part, Track, Type, View, button, dialog, grid, group, icon, paragraph, row, text,
    text_field,
};

/// Opens the window.
pub const KEY: &str = "settings.users.recovery-key";
pub const COPY: &str = "settings.recovery.copy";
/// The field for the words.
pub const TYPED: &str = "settings.recovery.typed";

/// What stands on the page.
pub fn part(page: &Users) -> View {
    let key = &page.recovery;
    let (words, does) = match (key.is_locked(), key.is_there()) {
        (true, _) => (
            "This computer can't open your saved passwords and encrypted files yet. Your recovery key opens them.",
            "Use Recovery Key…",
        ),
        (false, Some(false)) => (
            "24 words that bring back your saved passwords and encrypted files after a new installation. You have none yet.",
            "Make Recovery Key…",
        ),
        _ => (
            "24 words that bring back your saved passwords and encrypted files after a new installation.",
            "New Recovery Key…",
        ),
    };
    let words = match key.is_locked() {
        true => parts::warning("settings.users.locked", words),
        false => paragraph(words),
    };
    let line = row([
        icon("key", 32.0),
        words.grow(),
        button(KEY, does).enabled(key.is_there().is_some()).rigid(),
    ])
    .gap(12.0)
    .align(Align::Center);
    let notices = key.notices().iter().enumerate();
    let notices = notices.map(|(at, notice)| {
        parts::warning(&format!("settings.users.notice.{at}"), notice).margins(6.0, 0.0, 0.0, 0.0)
    });
    group(
        "settings.users.recovery",
        "Recovery key",
        [line].into_iter().chain(notices),
    )
}

pub fn recovery(step: &Step) -> View {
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
        Step::Start { replaces } => {
            let again = replaces.then(|| {
                more("You have one already. A new one takes its place, and the old one opens nothing any more.")
            });
            let content = [
                say(
                    "This key opens your passwords and encrypted files when this computer can't, as after a new installation.",
                ),
                more(
                    "It is 24 words. Write them down and store them away from this computer. Doma doesn't keep them.",
                ),
            ];
            dialog(
                "key",
                content.into_iter().chain(again),
                [next("Make a new key"), cancel()],
            )
        }
        Step::Making => dialog(
            "key",
            [say("Making your key")],
            [next("Make a new key").disabled(true), cancel()],
        ),
        Step::Words { words } => dialog(
            "key",
            [
                row([
                    say("Write these words down, in this order.").grow(),
                    button(COPY, "Copy to clipboard").rigid(),
                ])
                .gap(8.0)
                .align(Align::Center),
                sheet(words),
            ],
            [next("I have written them down").first_focus(), cancel()],
        ),
        Step::Repeat {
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
        Step::Use {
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
        Step::Done => dialog(
            "key",
            [
                say("Done."),
                more("Store the words in a safe place, away from this computer."),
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
        let number = text(format!("{}", at + 1)).soft().text_right().width(18.0);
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
