//! What is printed, for the sign in the tray, and the balloon when a printer needs somebody.
//!
//! CUPS says on the system bus when something changes, and only then somebody looks. It runs for a moment at the sign-in, and
//! after that only while there is something to print. Without printing, nothing in here does anything.

use super::{Tell, refusal, services};
use crate::model::tray::Printing;
use crate::model::{News, Refusal, plain};
use doma_printing::{Act, Changes, Cups, Document, Look, Stage, Trouble, words};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;
use zbus::Connection;

/// Follows the print service. `again` says that there may be one now, or none any more.
pub async fn follow(bus: Option<Connection>, again: Arc<Notify>, tell: Tell) {
    let cups = Cups::here();
    let mut balloons = Balloons::default();
    // It may be slow while the computer starts. After that, only `again` brings another try.
    let mut pauses = [30, 120, 600].map(Duration::from_secs).into_iter();
    loop {
        let mut pause = None;
        if cups.is_there() {
            let trouble = watch(&cups, bus.as_ref(), &again, &mut balloons, &tell).await;
            tracing::warn!("nothing is known about printers: {trouble:?}");
            tell(News::Printing(None));
            if let Some(bus) = &bus {
                balloons.take_back(bus, |_| true).await;
            }
            pause = pauses.next().filter(|_| trouble != Trouble::Gone);
        }
        match pause {
            Some(pause) => drop(tokio::time::timeout(pause, again.notified()).await),
            None => again.notified().await,
        }
    }
}

async fn watch(
    cups: &Cups,
    bus: Option<&Connection>,
    again: &Notify,
    balloons: &mut Balloons,
    tell: &Tell,
) -> Trouble {
    let mut changes = match Changes::of(cups).await {
        Ok(changes) => changes,
        Err(trouble) => return trouble,
    };
    let mut last = Look::default();
    loop {
        let mut is_new = false;
        match cups.look().await {
            Ok(look) => {
                is_new = look != last;
                if is_new {
                    tell(News::Printing(shown(&look)));
                    if let Some(bus) = bus {
                        balloons.say(bus, cups, &last, &look).await;
                    }
                }
                last = look;
            }
            Err(trouble) => tracing::warn!("the printers don't say what they do: {trouble:?}"),
        }
        let next = changes.next(is_new);
        tokio::pin!(next);
        loop {
            tokio::select! {
                goes_on = &mut next => match goes_on {
                    true => break,
                    false => return Trouble::Gone,
                },
                // Printing was turned off. As long as it is on, that is no reason to start CUPS for a look.
                () = again.notified() => if !cups.is_there() {
                    return Trouble::Gone;
                },
            }
        }
    }
}

pub async fn act(act: &Act) -> Result<(), Refusal> {
    let done = Cups::here().act(act).await;
    done.map_err(|trouble| refusal(words::trouble(trouble)))
}

/// How many letters of a name or a title fit into the menu of the sign.
const LONGEST: usize = 40;

/// What the sign is about: a printer that needs somebody, or else one that prints, or else one for which something waits.
pub fn shown(look: &Look) -> Option<Printing> {
    let first = |document: &Document| {
        let printer = look.printer(&document.printer);
        let needs = printer.is_some_and(|printer| words::needs_somebody(look, printer));
        (!needs, document.stage != Stage::Prints, document.number)
    };
    let document = look
        .documents
        .iter()
        .min_by_key(|document| first(document))?;
    let printer = look.printer(&document.printer)?;
    let of_it = || look.of(&printer.id);
    // The one that prints, also if it isn't the first.
    let document = of_it()
        .find(|document| document.stage == Stage::Prints)
        .unwrap_or(document);
    // A page in the web can have a title that fills the whole screen.
    let short = Document {
        title: plain(&document.title, LONGEST),
        ..document.clone()
    };
    Some(Printing {
        id: printer.id.clone(),
        name: plain(&printer.name, LONGEST),
        document: document.number,
        line: words::progress(&short),
        does: words::does(look, printer),
        needs_somebody: words::needs_somebody(look, printer),
        paused: printer.state == doma_printing::State::Paused,
    })
}

/// What has been said already, so that each thing is said once.
#[derive(Default)]
struct Balloons {
    /// The balloon of each printer that needs somebody, and what it says.
    printers: BTreeMap<String, (&'static str, u32)>,
}

impl Balloons {
    /// Takes back what is said about these printers, because it is over.
    async fn take_back(&mut self, bus: &Connection, which: impl Fn(&str) -> bool) {
        let over: Vec<String> = self
            .printers
            .keys()
            .filter(|id| which(id))
            .cloned()
            .collect();
        for id in over {
            if let Some((_, number)) = self.printers.remove(&id) {
                let _ = services::take_back(bus, number).await;
            }
        }
    }

    async fn say(&mut self, bus: &Connection, cups: &Cups, last: &Look, look: &Look) {
        let warns = async |id: &str, (title, text): (String, String)| {
            let address = format!("doma:printers/queue/{id}");
            let said = services::balloon(bus, "Printers", "warning", &title, &text, &address);
            said.await.unwrap_or_else(|why| {
                tracing::warn!("nobody hears about a printer: {}", why.text);
                0
            })
        };
        let mut wrong = BTreeSet::new();
        for printer in &look.printers {
            let (Some(problem), Some(document)) =
                (words::problem(printer), look.of(&printer.id).next())
            else {
                continue;
            };
            wrong.insert(printer.id.clone());
            let known = self.printers.get(&printer.id);
            if known.is_some_and(|(what, _)| *what == problem.what) {
                continue;
            }
            if let Some((_, old)) = known {
                let _ = services::take_back(bus, *old).await;
            }
            let number = warns(&printer.id, words::balloon(printer, problem, document)).await;
            self.printers
                .insert(printer.id.clone(), (problem.what, number));
        }
        // It has paper again.
        self.take_back(bus, |id| !wrong.contains(id)).await;
        // What isn't there any more is printed, cancelled, or it didn't work out.
        let is_open = |number: i32| look.documents.iter().any(|one| one.number == number);
        for gone in last.documents.iter().filter(|one| !is_open(one.number)) {
            if let Ok(document) = cups.document(gone.number).await
                && document.stage == Stage::Failed
            {
                let said = words::failed(&document, look.printer(&document.printer));
                warns(&document.printer, said).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_printing::Printer;

    #[test]
    fn a_long_title_does_not_make_a_menu_as_wide_as_the_screen() {
        let printer = Printer {
            id: "hp".into(),
            name: "n".repeat(120),
            ..Printer::default()
        };
        let document = Document {
            number: 1,
            printer: "hp".into(),
            title: "t".repeat(120),
            stage: Stage::Prints,
            pages: Some(5),
            printed: 1,
            kilobytes: 1,
            since: None,
            begun: None,
        };
        let shown = shown(&Look {
            printers: vec![printer],
            documents: vec![document],
        })
        .unwrap();
        assert_eq!(shown.name.chars().count(), LONGEST + 1);
        assert!(shown.line.ends_with("t…”, page 2 of 5"), "{}", shown.line);
        assert!(shown.line.chars().count() < 60);
    }
}
