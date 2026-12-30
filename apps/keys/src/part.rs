//! A window of Doma Keys beside the main one, such as **Import** or **Computers**. Each is a file of its own and knows nothing of the
//! others. The main window opens it, hands it what happens in it, and closes it when it is done.

use doma_keys::window::Page;
use doma_keys::{Client, Refusal, Reply, Request};
use doma_toolkit::{Cx, Event, View, ViewCx, WindowSpec};
use std::any::Any;

/// What slow work sends back to the app.
pub enum Msg {
    /// Something has happened in the service.
    Happened(doma_keys::Event),
    /// The answer to [`ask`]. `to` is the [`Part::key`] of whoever has asked, or `keys` for the main window, and `what` is theirs.
    Answer {
        to: &'static str,
        what: u32,
        answer: Result<Reply, Refusal>,
    },
    /// Other work of a part, such as reading a file.
    Done {
        to: &'static str,
        what: u32,
        done: Box<dyn Any + Send>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stays {
    Open,
    Closes,
}

pub trait Part {
    /// The name of its window. The names of its controls begin with it, too: `import`, `import.choose`.
    fn key(&self) -> &'static str;

    fn window(&self) -> WindowSpec;

    fn view(&self, cx: &ViewCx) -> View;

    /// Something happened in its window. A click on its close button comes here as well.
    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) -> Stays;

    /// The answer to what it has asked, or its work is done.
    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Stays;

    /// Doma Keys was locked. It closes unless it has a reason to stay, and forgets what is secret in any case.
    fn locked(&mut self) -> Stays {
        Stays::Closes
    }
}

/// Asks the service in the background, because it may wait for the owner or for the disk.
pub fn ask(cx: &mut Cx<Msg>, to: &'static str, what: u32, request: Request) {
    cx.work(move || Msg::Answer {
        to,
        what,
        answer: Client::connect().and_then(|mut keys| keys.ask(&request)),
    });
}

/// The window for this page, if it has one of its own.
pub fn open(page: Page) -> Option<Box<dyn Part>> {
    match page {
        Page::Unlock => crate::unlock::open(),
        Page::Computers => crate::computers::open(),
        Page::Import => crate::import::open(),
        Page::Export => crate::export::open(),
        Page::Generator => crate::generator::open(),
        Page::Items | Page::Allowed | Page::Log | Page::ToLookAt | Page::Deleted => None,
    }
}
