//! Does what a model wants done, with the toolkit's background thread.

use crate::link::Link;
use crate::service::{Ask, Heard};
use doma_toolkit::Cx;

/// What comes back to an app.
#[derive(Debug)]
pub enum Msg {
    Heard(Box<Heard>),
    /// The time of an [`Ask::Tick`] has passed.
    Tick,
}

/// Connects an app to the services. `bus` is another bus than the session's, for tests.
pub fn connect(bus: Option<String>, cx: &mut Cx<Msg>) -> Link {
    let sender = cx.sender();
    Link::on(bus, move |signal| {
        sender.send(Msg::Heard(Box::new(Heard::Signal(signal))))
    })
}

/// Asks everything at once, and waits for nothing.
pub fn carry_out(asks: Vec<Ask>, link: &Link, cx: &mut Cx<Msg>) {
    for ask in asks {
        match ask {
            Ask::Call(ticket, call) => {
                let link = link.clone();
                cx.spawn(async move {
                    Msg::Heard(Box::new(Heard::Answer(ticket, link.ask(call).await)))
                });
            }
            Ask::Tick(after) => cx.after(after, Msg::Tick),
        }
    }
}
