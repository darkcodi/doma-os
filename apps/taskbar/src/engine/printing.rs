//! What is printed, for the sign in the tray, and the balloon when a printer needs somebody.
//!
//! CUPS says on the system bus when something changes, and only then somebody looks. It runs for a moment at the sign-in, and
//! after that only while there is something to print. Without printing, nothing in here does anything.

use super::{Tell, refusal, services};
use crate::model::tray::Printing;
use crate::model::{News, Refusal};
use doma_printing::{Act, Changes, Cups, Document, Look, Stage, Trouble, words};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use tokio::sync::Notify;
use zbus::Connection;

/// Follows the print service. `again` says that there may be one now.
pub async fn follow(bus: Option<Connection>, again: Arc<Notify>, tell: Tell) {
    let cups = Cups::here();
    loop {
        if cups.is_there() {
            let trouble = watch(&cups, bus.as_ref(), &tell).await;
            tracing::warn!("nothing is known about printers: {trouble:?}");
            tell(News::Printing(None));
        }
        again.notified().await;
    }
}

async fn watch(cups: &Cups, bus: Option<&Connection>, tell: &Tell) -> Trouble {
    let mut changes = match Changes::of(cups).await {
        Ok(changes) => changes,
        Err(trouble) => return trouble,
    };
    let mut balloons = Balloons::default();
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
        if !changes.next(is_new).await {
            return Trouble::Gone;
        }
    }
}

pub async fn act(act: &Act) -> Result<(), Refusal> {
    let done = Cups::here().act(act).await;
    done.map_err(|trouble| refusal(words::trouble(trouble)))
}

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
    Some(Printing {
        id: printer.id.clone(),
        name: printer.name.clone(),
        document: document.number,
        line: words::progress(document),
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
        let over: Vec<String> = self
            .printers
            .keys()
            .filter(|id| !wrong.contains(*id))
            .cloned()
            .collect();
        for id in over {
            if let Some((_, number)) = self.printers.remove(&id) {
                let _ = services::take_back(bus, number).await;
            }
        }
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
