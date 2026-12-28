//! The sentences about printers and documents: what is wrong, and what one does right now.

use crate::cups::{Document, Look, Paper, Printer, Stage, State};
use crate::{Trouble, ipp};

/// What is wrong with a printer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Problem {
    /// Goes after its name: `has no paper`.
    pub what: &'static str,
    /// Documents go on by themselves once it is over. Otherwise, the printer has to be told.
    pub by_itself: bool,
}

/// The beginnings of the keywords of IPP that mean that a printer needs somebody, the most urgent first. What is only a warning
/// is left out: the printer goes on.
const PROBLEMS: &[(&str, &str)] = &[
    ("media-jam", "has jammed paper"),
    ("media-empty", "has no paper"),
    ("media-needed", "needs other paper"),
    ("input-tray-missing", "misses its paper tray"),
    ("output-tray-missing", "misses its output tray"),
    ("output-area-full", "has a full output tray"),
    ("cover-open", "is open"),
    ("door-open", "is open"),
    ("interlock-open", "is open"),
    ("toner-empty", "has no toner"),
    ("marker-supply-empty", "has no ink or toner"),
    ("marker-waste-full", "has a full waste container"),
    ("opc-life-over", "needs a new drum"),
    ("developer-empty", "needs a new drum"),
    ("fuser-", "has a problem inside"),
    ("spool-area-full", "has no room for more documents"),
    ("offline", "doesn't answer"),
    ("shutdown", "is switched off"),
    ("timed-out", "doesn't answer"),
    ("connecting-to-device", "doesn't answer"),
    ("cups-remote-stopped", "is paused at the printer"),
    ("stopped-partly", "has a problem inside"),
    ("other", "has a problem"),
];

/// What is wrong with this printer. `None` if nothing is, or if somebody has only paused it.
pub fn problem(printer: &Printer) -> Option<Problem> {
    let said = |keyword: &str| {
        let mut reasons = printer.reasons.iter();
        reasons.any(|reason| {
            let only_a_warning = reason.ends_with("-warning") || reason.ends_with("-report");
            // A printer that sleeps takes a moment to answer. CUPS says "report" then, and later that it is offline.
            let counts = !only_a_warning || reason.starts_with("offline");
            reason.starts_with(keyword) && counts
        })
    };
    // Asking takes a moment with every document, and only while it lasts it is worth a word.
    let known = PROBLEMS
        .iter()
        .filter(|(keyword, _)| *keyword != "connecting-to-device")
        .find(|(keyword, _)| said(keyword));
    known.map(|(_, what)| Problem {
        what,
        by_itself: printer.state != State::Paused,
    })
}

/// Whether somebody should look after this printer: something is wrong, and a document waits for it.
pub fn needs_somebody(look: &Look, printer: &Printer) -> bool {
    problem(printer).is_some() && look.of(&printer.id).next().is_some()
}

/// What a printer does, in a line: `Printing page 2 of 5`.
pub fn does(look: &Look, printer: &Printer) -> String {
    if let Some(problem) = problem(printer) {
        return capital(problem.what);
    }
    let printing = look
        .of(&printer.id)
        .find(|document| document.stage == Stage::Prints);
    match (printer.state, printing) {
        (State::Paused, _) => "Paused".into(),
        (_, Some(document)) => match (page(document), document.pages) {
            (Some(page), Some(pages)) => format!("Printing page {page} of {pages}"),
            (Some(page), None) => format!("Printing page {page}"),
            (None, _) => "Printing".into(),
        },
        _ => "Ready".into(),
    }
}

/// The page that is being printed. `None` if the printer hasn't said so yet. One that has started again counts on, so the last
/// page is the highest.
fn page(document: &Document) -> Option<u32> {
    let page = (document.printed > 0).then_some(document.printed + 1)?;
    Some(document.pages.map_or(page, |pages| page.min(pages)))
}

/// The state of a document, as in the window with what waits.
pub fn stage(document: &Document, printer: Option<&Printer>) -> String {
    let waits = |why: &str| match why {
        "" => "Waits".into(),
        why => format!("Waits, the printer {why}"),
    };
    let wrong = printer.and_then(problem).map(|problem| problem.what);
    match document.stage {
        Stage::Held => "Paused".into(),
        Stage::Prints => match (wrong, page(document)) {
            (Some(why), _) => waits(why),
            (None, Some(page)) => format!("Printing page {page}"),
            (None, None) => "Printing".into(),
        },
        Stage::Waits => waits(""),
        Stage::Stopped => waits(wrong.unwrap_or_default()),
        Stage::Printed => "Printed".into(),
        Stage::Cancelled => "Cancelled".into(),
        Stage::Failed => "Not printed".into(),
    }
}

/// `“Shot list.pdf”, page 2 of 5`
pub fn progress(document: &Document) -> String {
    let title = &document.title;
    match (document.stage, page(document), document.pages) {
        (Stage::Prints, Some(page), Some(pages)) => format!("“{title}”, page {page} of {pages}"),
        (Stage::Prints, Some(page), None) => format!("“{title}”, page {page}"),
        _ => format!("“{title}”"),
    }
}

/// `1 document waits`. What prints doesn't wait.
pub fn waiting(look: &Look, printer: &Printer) -> Option<String> {
    let documents = look.of(&printer.id);
    let count = documents
        .filter(|document| document.stage != Stage::Prints)
        .count();
    match count {
        0 => None,
        1 => Some("1 document waits".into()),
        count => Some(format!("{count} documents wait")),
    }
}

/// What is left of something, as far as there is something to do: the last of it, or the only one there is.
/// `58% toner left`
pub fn left(printer: &Printer) -> Option<String> {
    let used = printer.supplies.iter().filter(|supply| {
        let kinds = ["toner", "ink", "ribbon", "solid-wax"];
        kinds.iter().any(|kind| supply.kind.contains(kind)) && !supply.kind.contains("waste")
    });
    let used: Vec<_> = used.collect();
    match used.as_slice() {
        [] => None,
        [one] => {
            let what = if one.kind.contains("toner") {
                "toner"
            } else {
                "ink"
            };
            Some(format!("{}% {what} left", one.percent))
        }
        several => {
            let least = several.iter().min_by_key(|supply| supply.percent)?;
            (least.percent <= 20).then(|| format!("{}% left of {}", least.percent, least.name))
        }
    }
}

/// `A4, A5, letter`
pub fn paper(printer: &Printer) -> String {
    let names = printer.paper.iter().map(|paper| match paper {
        Paper::A3 => "A3",
        Paper::A4 => "A4",
        Paper::A5 => "A5",
        Paper::A6 => "A6",
        Paper::B5 => "B5",
        Paper::Letter => "letter",
        Paper::Legal => "legal",
        Paper::Tabloid => "tabloid",
    });
    names.collect::<Vec<_>>().join(", ")
}

/// Whether it is plugged in and not in the network, as far as its address says so.
pub fn is_on_usb(printer: &Printer) -> bool {
    let address = printer.address.to_ascii_lowercase();
    let name = address.replace("%20", " ");
    // A printer on USB that needs no driver answers on this computer, as if it were in the network.
    address.starts_with("usb://")
        || name.contains("(usb)")
        || ["://localhost", "://127.0.0.1"]
            .iter()
            .any(|here| address.contains(here))
}

/// The balloon about a printer that needs somebody: a title and a sentence.
pub fn balloon(printer: &Printer, problem: Problem, document: &Document) -> (String, String) {
    let title = &document.title;
    let text = match problem.by_itself {
        true => format!("“{title}” waits for it, and goes on by itself. Click here to see it."),
        false => {
            format!("“{title}” waits. Click here and choose Go on when the printer is ready.")
        }
    };
    (format!("{} {}", printer.name, problem.what), text)
}

/// The balloon about a document that didn't work out.
pub fn failed(document: &Document, printer: Option<&Printer>) -> (String, String) {
    let printer = printer.map_or(document.printer.as_str(), |printer| printer.name.as_str());
    (
        format!("“{}” wasn't printed", document.title),
        format!("{printer} couldn't print it. Click here to see the printer, and print it again."),
    )
}

/// Why something didn't work.
pub fn trouble(trouble: Trouble) -> &'static str {
    match trouble {
        Trouble::Gone => "The print service isn't running. Event Viewer may say why.",
        Trouble::Late => "The print service doesn't answer. Try it again in a moment.",
        Trouble::Unreadable => "The print service gave an answer that Doma can't read.",
        Trouble::NotAllowed => "Only the owner of this computer can do that.",
        Trouble::NotFound => "It isn't there any more.",
        Trouble::Unreachable => {
            "Nobody answers at this address. Is the printer switched on, and in the same network?"
        }
        Trouble::NeedsDriver => "This printer can't print without a driver.",
        Trouble::Refused => "The print service didn't want to. Event Viewer says why.",
    }
}

fn capital(text: &str) -> String {
    let mut letters = text.chars();
    let first = letters.next().map(|letter| letter.to_uppercase());
    first.into_iter().flatten().chain(letters).collect()
}

/// A name that somebody has typed for a printer.
pub fn name(typed: &str) -> Option<String> {
    Some(ipp::clean(typed)).filter(|name| !name.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn printer(reasons: &[&str]) -> Printer {
        Printer {
            id: "canon".into(),
            name: "Canon TS5300".into(),
            reasons: reasons.iter().map(|reason| (*reason).into()).collect(),
            ..Printer::default()
        }
    }

    fn document() -> Document {
        Document {
            number: 1,
            printer: "canon".into(),
            title: "Boarding pass".into(),
            stage: Stage::Prints,
            pages: Some(5),
            printed: 1,
            kilobytes: 3,
            since: None,
        }
    }

    #[test]
    fn what_is_wrong_is_said_in_plain_words() {
        let of = |reasons: &[&str]| problem(&printer(reasons)).map(|problem| problem.what);
        assert_eq!(of(&["media-empty-error", "other"]), Some("has no paper"));
        assert_eq!(of(&["media-empty"]), Some("has no paper"));
        assert_eq!(of(&["offline-report"]), Some("doesn't answer"));
        for nothing in ["toner-low-warning", "paused", "connecting-to-device", "x"] {
            assert_eq!(of(&[nothing]), None, "{nothing}");
        }
        let canon = printer(&["media-empty-error"]);
        let (title, text) = balloon(&canon, problem(&canon).unwrap(), &document());
        assert_eq!(title, "Canon TS5300 has no paper");
        assert_eq!(
            text,
            "“Boarding pass” waits for it, and goes on by itself. Click here to see it."
        );
    }

    #[test]
    fn a_page_is_never_behind_the_last_one() {
        let mut look = Look {
            printers: vec![printer(&[])],
            documents: vec![document()],
        };
        assert_eq!(does(&look, &look.printers[0]), "Printing page 2 of 5");
        look.documents[0].printed = 9;
        assert_eq!(progress(&look.documents[0]), "“Boarding pass”, page 5 of 5");
        look.documents[0].printed = 0;
        assert_eq!(does(&look, &look.printers[0]), "Printing");
        assert_eq!(waiting(&look, &look.printers[0]), None);
        look.documents[0].stage = Stage::Held;
        assert_eq!(
            waiting(&look, &look.printers[0]).unwrap(),
            "1 document waits"
        );
    }
}
