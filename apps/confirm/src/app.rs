//! The prompt: one window for the oldest question, and none while nobody asks.

use crate::bus::{self, News};
use crate::prompts::{Prompts, Shown, Ticket};
use doma_toolkit::*;
use doma_tray::parts;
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

/// Rows that show at once. More of them scroll.
const ROWS: usize = 8;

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

    fn decide(&mut self, ticket: Ticket, yes: bool, cx: &mut Cx<Msg>) {
        if let Some(ticket) = self.prompts.decide(ticket, yes) {
            if let Some(answer) = self.answers.remove(&ticket) {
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

    fn question(&self, shown: &Shown, cx: &ViewCx) -> View {
        let look = cx.look();
        let mut words = vec![paragraph(shown.text.as_str()).id("confirm.text").strong()];
        if !shown.changes.is_empty() {
            let count = shown.changes.len();
            let rows = List::new("confirm.changes", count)
                .name("What would change")
                .show(cx, |at| {
                    let change = &shown.changes[at];
                    let words = text(change.text.as_str()).grow();
                    row([if change.sensitive {
                        words.strong()
                    } else {
                        words
                    }])
                    .paddings(
                        0.0,
                        look.size.list.item_padding,
                        0.0,
                        look.size.list.item_padding,
                    )
                    .name(change.text.as_str())
                    .profile_key(change.key.as_str())
                });
            let height = count.min(ROWS) as f32 * look.size.row + 2.0;
            words.push(
                rows.surface(Part::Sunk)
                    .height(height)
                    .margins(3.0, 1.0, 3.0, 1.0)
                    .rigid(),
            );
        }
        words.push(label("confirm.program", shown.program.as_str()).cut_middle());
        words.push(paragraph(shown.more).soft());
        if shown.behind > 0 {
            let waiting = match shown.behind {
                1 => "One more question waits behind this one.".into(),
                more => format!("{more} more questions wait behind this one."),
            };
            words.push(label("confirm.behind", waiting).soft());
        }
        let buttons = vec![
            button("confirm.allow", "Allow").enabled(shown.can_allow),
            button("confirm.deny", "Don't allow")
                .on_return()
                .on_escape()
                .first_focus(),
        ];
        parts::question("question", column(words).gap(7.0), buttons, look)
            .min_height(look.size.alert.height - parts::frame(look))
    }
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
        let look = Look::built_in();
        let width = look.size.alert.width - parts::frame(look);
        let mut window = WindowSpec::new(key(ticket), "Allow this?", width, 0.0);
        window.size = Extent::FitHeight(width);
        window.resizable = false;
        vec![window]
    }

    fn view(&self, _: &str, cx: &ViewCx) -> View {
        match self.prompts.shown() {
            Some(shown) => self.question(&shown, cx),
            None => View::new(),
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        // The window says which question it is about, not whatever is on top by now.
        let Some(ticket) = self.shown.filter(|ticket| key(*ticket) == event.window) else {
            return;
        };
        match (event.id.as_str(), event.what) {
            ("confirm.allow", What::Activate) => self.decide(ticket, true, cx),
            ("confirm.deny", What::Activate) | ("", What::Close) | (_, What::Cancel) => {
                self.decide(ticket, false, cx)
            }
            _ => {}
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::News(News::Asked(ticket, ask, answer)) => {
                self.asked += 1;
                // Too many wait already: dropping the answer says no.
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
