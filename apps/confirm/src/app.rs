//! The prompt: one window for the oldest question, and none while nobody asks.

use crate::bus::{self, News};
use crate::prompts::{self, By, Prompts, Shown, Ticket};
use doma_changes::words::breakable;
use doma_toolkit::*;
use std::collections::HashMap;
use std::time::Duration;
use tokio::sync::oneshot;

pub const APP: AppInfo = AppInfo {
    id: "confirm",
    name: "Doma",
};

/// Long enough to notice that something appeared, and too short to be in the way.
const LOOK_FIRST: Duration = Duration::from_millis(700);

/// The program ends when nobody has asked for this long. The bus starts it again.
const STAY: Duration = Duration::from_secs(30);

/// Rows with changes that show at once. More of them scroll.
const ROWS: f32 = 8.0;

/// So many changes are listed, and all that are sensitive. Nobody reads more of them, and each one has to be laid out.
const LISTED: usize = 300;

pub enum Msg {
    News(News),
    /// The window with this question has been there for a moment.
    Seen(Ticket),
    /// Nothing happened since so many questions had been asked.
    Idle(u64),
}

pub struct Confirm {
    prompts: Prompts,
    answers: HashMap<Ticket, oneshot::Sender<bool>>,
    /// The question on screen.
    shown: Option<Ticket>,
    asked: u64,
    /// Without it, nobody can ask.
    ended: bool,
}

impl Confirm {
    pub fn new(start: Start, cx: &mut Cx<Msg>) -> Confirm {
        Confirm::on(None, start, cx)
    }

    /// Takes questions on another bus than the session's. For tests.
    pub fn on(address: Option<String>, _: Start, cx: &mut Cx<Msg>) -> Confirm {
        cx.listen(|sender| async move {
            let news = sender.clone();
            let serving = bus::serve(address.as_deref(), move |said| news.send(Msg::News(said)));
            let why = match serving.await {
                // Dropping the connection would give the name back.
                Ok(connection) => {
                    connection.closed().await;
                    "the bus has gone".into()
                }
                Err(error) => error.to_string(),
            };
            sender.send(Msg::News(News::Closed(why)));
        });
        cx.after(STAY, Msg::Idle(0));
        Confirm {
            prompts: Prompts::default(),
            answers: HashMap::new(),
            shown: None,
            asked: 0,
            ended: false,
        }
    }

    /// `None`: the window was closed, and that is no answer.
    fn decide(&mut self, ticket: Ticket, says: Option<bool>, cx: &mut Cx<Msg>) {
        if let Some(ticket) = self.prompts.decide(ticket, says == Some(true)) {
            if let (Some(answer), Some(yes)) = (self.answers.remove(&ticket), says) {
                // Whoever asked may have gone. Then there is nobody to tell.
                let _ = answer.send(yes);
            }
            self.show_next(cx);
        }
    }

    /// Every question gets a window of its own, so that a click on the last one can't reach the next.
    fn show_next(&mut self, cx: &mut Cx<Msg>) {
        let next = self.prompts.shown().map(|shown| shown.ticket);
        if next == self.shown {
            return;
        }
        self.shown = next;
        match next {
            Some(ticket) => cx.after(LOOK_FIRST, Msg::Seen(ticket)),
            None => cx.after(STAY, Msg::Idle(self.asked)),
        }
    }

    fn question(&self, shown: &Shown) -> View {
        let mut words = vec![
            paragraph(shown.text.as_str()).id("confirm.text"),
            facts(shown).margins(10.0, 0.0, 10.0, 0.0),
            paragraph(shown.more.as_str()),
        ];
        if shown.behind > 0 {
            let waiting = match shown.behind {
                1 => "One more question waits behind this one.".into(),
                more => format!("{more} more questions wait behind this one."),
            };
            let waiting = label("confirm.behind", waiting).soft();
            words.push(waiting.margins(8.0, 0.0, 0.0, 0.0));
        }
        let least = Look::built_in().size.message.buttons;
        let buttons = [
            button("confirm.allow", "Allow").enabled(shown.can_allow),
            button("confirm.deny", "Don't allow")
                .on_return()
                .on_escape()
                .first_focus(),
        ];
        in_the_middle(dialog(
            "question",
            words,
            buttons.map(|view| view.min_width(least)),
        ))
        .name(shown.text.as_str())
        .role(Kit::AlertDialog)
    }
}

/// Who asks and what would change, in one sunken list. Who asks stays in sight when the changes scroll.
fn facts(shown: &Shown) -> View {
    let fact = |what: &str, value: View| row([text(what).width(64.0), value.grow()]);
    let mut rows: Vec<View> = match &shown.by {
        By::Program { path, process } => vec![
            fact(
                "Program:",
                label("confirm.program", path.as_str()).cut_middle(),
            ),
            fact("Process:", label("confirm.process", process.to_string())),
        ],
        By::Files(files) => {
            let file = |(at, path): (usize, &String)| {
                let id = format!("confirm.file.{}", at + 1);
                fact("File:", label(id, path.as_str()).cut_middle())
            };
            files.iter().enumerate().map(file).collect()
        }
    };
    if !shown.changes.is_empty() {
        rows.push(text("Changes:"));
    }
    let who = column(rows).gap(2.0).paddings(6.0, 8.0, 4.0, 8.0).rigid();
    let changes = (!shown.changes.is_empty()).then(|| changes(&shown.changes));
    column(std::iter::once(who).chain(changes)).surface(Part::Sunk)
}

/// One change after the other. A long one goes on in the next line, because it can be a command, and nobody should agree to one
/// whose end is missing.
fn changes(changes: &[prompts::Change]) -> View {
    let line = |words: View| {
        row([words.grow()])
            .paddings(1.0, 8.0, 1.0, 20.0)
            .role(Kit::ListItem)
            .rigid()
    };
    // They come first, and nobody should agree to one that doesn't show.
    let sensitive = changes.iter().filter(|change| change.sensitive).count();
    let listed = LISTED.max(sensitive);
    let shown = changes.iter().take(listed).map(|change| {
        line(paragraph(breakable(&change.text)).when(change.sensitive, View::strong))
            .name(change.text.as_str())
            .profile_key(change.key.as_str())
    });
    let left_out = changes.len().saturating_sub(listed);
    let more = (left_out > 0).then(|| line(text(format!("and {left_out} more")).strong()));
    let row = Look::built_in().size.row;
    scroll(
        "confirm.changes",
        column(shown.chain(more)).paddings(0.0, 0.0, 5.0, 0.0),
    )
    .name("What would change")
    .role(Kit::List)
    .bar_when_needed()
    .max_height(ROWS * row + 5.0)
    .share(0.0)
    .rigid()
}

fn key(ticket: Ticket) -> String {
    format!("confirm-{ticket}")
}

impl App for Confirm {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        let Some(ticket) = self.shown.filter(|_| !self.ended) else {
            return Vec::new();
        };
        vec![WindowSpec::alert(key(ticket), "Allow this?", "").icon("question")]
    }

    fn view(&self, _: &str, _: &ViewCx) -> View {
        match self.prompts.shown() {
            Some(shown) => self.question(&shown),
            None => View::new(),
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        // The window says which question it is about, not whatever is on top by now.
        let Some(ticket) = self.shown.filter(|ticket| key(*ticket) == event.window) else {
            return;
        };
        match (event.id.as_str(), event.what) {
            ("confirm.allow", What::Activate) => self.decide(ticket, Some(true), cx),
            ("confirm.deny", What::Activate) => self.decide(ticket, Some(false), cx),
            ("", What::Close) | (_, What::Cancel) => self.decide(ticket, None, cx),
            _ => {}
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::News(News::Asked(ticket, ask, answer)) => {
                self.asked += 1;
                // Too many wait already: dropping the answer says that nobody has given one.
                if self.prompts.ask(ticket, ask) {
                    self.answers.insert(ticket, answer);
                    self.show_next(cx);
                }
            }
            Msg::News(News::Gone(ticket)) => {
                self.prompts.forget(ticket);
                self.answers.remove(&ticket);
                self.show_next(cx);
            }
            Msg::News(News::Closed(why)) => {
                tracing::error!("Nobody can ask here: {why}");
                self.ended = true;
                cx.quit();
            }
            Msg::Seen(ticket) => self.prompts.has_been_seen(ticket),
            Msg::Idle(asked) => {
                if asked == self.asked && self.prompts.is_empty() {
                    cx.quit();
                }
            }
        }
    }

    fn stays_without_windows(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests;
