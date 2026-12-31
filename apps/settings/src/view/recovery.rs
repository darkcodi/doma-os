//! The recovery key on the page Users and Passwords, and the window with its steps.

use super::parts;
use crate::pages::users::Users;
use crate::pages::users::recovery::{Status, Step};
use doma_toolkit::{
    Align, Part, Track, Type, View, button, column, dialog, grid, group, icon, paragraph, row,
    text, text_field,
};

/// Opens the window.
pub const KEY: &str = "settings.users.recovery-key";
pub const COPY: &str = "settings.recovery.copy";
/// The field for the words.
pub const TYPED: &str = "settings.recovery.typed";

/// What stands on the page.
pub fn part(page: &Users) -> View {
    let key = &page.recovery;
    let beside = |words: View, does: &str, enabled| {
        row([
            icon("key", 32.0),
            words.grow(),
            button(KEY, does).enabled(enabled).rigid(),
        ])
        .gap(12.0)
        .align(Align::Center)
        // An odd row height keeps one line of text level with the button beside the 32 px icon.
        .min_height(33.0)
    };
    let line = match key.status() {
        Status::Locked => beside(
            parts::warning(
                "settings.users.locked",
                "This computer can't open your saved passwords and encrypted files yet. Your recovery key opens them.",
            ),
            "Use Recovery Key…",
            true,
        ),
        Status::Missing => beside(
            paragraph(
                "24 words that bring back your saved passwords and encrypted files after a new installation. You have none yet.",
            ),
            "Make Recovery Key…",
            true,
        ),
        Status::Checking => beside(
            paragraph("Checking your recovery key…"),
            "Recovery Key…",
            false,
        ),
        Status::Failed(why) => beside(
            parts::warning("settings.users.key-error", why),
            "Recovery Key…",
            false,
        ),
        Status::Allowed(None) => beside(
            paragraph("The public key ID isn't available."),
            "Replace Recovery Key…",
            true,
        ),
        Status::Allowed(Some(id)) => {
            let words = column([
                paragraph("Your recovery key is set up.").strong(),
                parts::words(
                    "settings.users.key-id",
                    format!("Public key ID:  {}", id.replace(' ', "  ")),
                )
                .text(Type::Mono),
                paragraph("Keep the 24 words away from this computer."),
                button(KEY, "Replace Recovery Key…")
                    .align_self(Align::End)
                    .margins(4.0, 0.0, 0.0, 0.0),
            ])
            .gap(4.0);
            row([icon("key", 32.0), words.grow()])
                .gap(12.0)
                .align(Align::Start)
        }
    };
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
        Step::Replace(id) => {
            let question = match id {
                Some(id) => format!("Replace recovery key {id}?"),
                None => "Replace your recovery key?".into(),
            };
            dialog(
                "warning",
                [
                    say(&question),
                    paragraph("Doma will use the new key to re-encrypt the saved passwords and encrypted files this computer can open.").margins(9.0, 0.0, 0.0, 0.0),
                    paragraph("Keep the old 24 words. You may need them to open earlier versions in your repository.").margins(9.0, 0.0, 0.0, 0.0),
                    more("Write down the new 24 words. Nothing changes until you choose Save."),
                ],
                [button("settings.recovery.next", "Make a new key"), cancel().first_focus().on_return()],
            )
        }
        Step::Start => {
            let content = [
                say(
                    "This key opens your passwords and encrypted files when this computer can't, as after a new installation.",
                ),
                more(
                    "It is 24 words. Write them down and store them away from this computer. Doma doesn't keep them.",
                ),
            ];
            dialog("key", content, [next("Make a new key"), cancel()])
        }
        Step::Making => dialog(
            "key",
            [say("Making your key")],
            [next("Make a new key").disabled(true), cancel()],
        ),
        Step::Words { words, .. } => dialog(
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
                    cancel().disabled(*busy),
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
                    cancel().disabled(*busy),
                ],
            )
        }
        Step::Stopped(why) => dialog(
            "warning",
            [say(why)],
            [button("settings.recovery.done", "OK")
                .on_return()
                .on_escape()],
        ),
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
