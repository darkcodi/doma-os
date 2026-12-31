//! A window of Doma Keys beside the main one, such as **Import** or **Computers**. Each is a file of its own and knows nothing of the
//! others. The main window opens it, hands it what happens in it, and closes it when it is done.

use doma_keys::window::{Page, Place};
use doma_keys::{Client, Refusal, Reply, Request, Secret, door};
use doma_toolkit::{Cx, Event, View, ViewCx, WindowSpec};
use std::any::Any;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// What slow work sends back to the app.
pub enum Msg {
    /// Something has happened in the service. Every open part hears it.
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
    /// See [`go_to`].
    GoTo(Place),
    /// See [`words`].
    Words,
    /// See [`hand_over`].
    Made(Secret),
    /// See [`copy`].
    Copied { what: String, secret: Secret },
    /// See [`site`].
    Site(String),
    /// See [`app`].
    App(OtherApp),
    /// What the main window has asked for itself.
    Own(crate::app::Own),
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

    /// Once, before the first [`view`](Part::view): asks for what the window needs.
    fn opened(&mut self, cx: &mut Cx<Msg>) {
        let _ = cx;
    }

    fn view(&self, cx: &ViewCx) -> View;

    /// Something happened in its window. A click on its close button comes here as well.
    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) -> Stays;

    /// The answer to what it has asked, its work is done, or something [has happened](Msg::Happened) in the service.
    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Stays;

    /// Doma Keys was locked. It closes unless it has a reason to stay, and forgets what is secret in any case.
    fn locked(&mut self) -> Stays {
        Stays::Closes
    }
}

thread_local! {
    static AT: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// From now on, everything that this thread asks goes to this socket. For a test with a made-up Doma Keys of its own, because several of
/// them run in one process.
pub fn at(socket: &Path) {
    AT.set(Some(socket.into()));
}

/// Where the service listens. An app does everything on one thread, and [`at`] was called there.
pub(crate) fn socket() -> Option<PathBuf> {
    AT.with_borrow(Clone::clone)
        .or_else(|| door::folder().map(|folder| folder.join("owner")))
}

pub(crate) fn connect(socket: Option<PathBuf>) -> Result<Client, Refusal> {
    Client::at(&socket.ok_or(Refusal::NotThere)?)
}

/// Connections that wait for the next question, because the service has to find out anew who asks at each new one.
static WAITING: Mutex<Vec<(PathBuf, Client)>> = Mutex::new(Vec::new());
const MOST: usize = 2;

/// Asks one question after the other in the same thread, and lets the next one have the connection.
pub(crate) fn with_client<T>(
    socket: Option<PathBuf>,
    work: impl FnOnce(&mut Client) -> Result<T, Refusal>,
) -> Result<T, Refusal> {
    let waiting = || WAITING.lock().unwrap_or_else(PoisonError::into_inner);
    let socket = socket.ok_or(Refusal::NotThere)?;
    let there = {
        let mut waiting = waiting();
        let at = waiting.iter().position(|(at, _)| *at == socket);
        at.map(|at| waiting.swap_remove(at).1)
    };
    let mut client = match there {
        Some(client) => client,
        None => Client::at(&socket)?,
    };
    let done = work(&mut client);
    if !matches!(done, Err(Refusal::NotThere)) {
        let mut waiting = waiting();
        if waiting.len() < MOST {
            waiting.push((socket, client));
        }
    }
    done
}

/// Asks the service in the background, because it may wait for the owner or for the disk.
pub fn ask(cx: &mut Cx<Msg>, to: &'static str, what: u32, request: Request) {
    let socket = socket();
    cx.work(move || Msg::Answer {
        to,
        what,
        answer: with_client(socket, |keys| keys.ask(&request)),
    });
}

/// Shows this place in the main window, or opens the part that belongs to it.
pub fn go_to(cx: &mut Cx<Msg>, place: Place) {
    cx.sender().send(Msg::GoTo(place));
}

/// Opens the window for the 24 words, for a part that has put something in and closes now.
pub fn words(cx: &mut Cx<Msg>) {
    cx.sender().send(Msg::Words);
}

/// Opens a page in the browser. If that doesn't work, the main window says why.
pub fn site(cx: &mut Cx<Msg>, address: &str) {
    cx.sender().send(Msg::Site(address.into()));
}

/// Another app that a part can open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OtherApp {
    /// The app of 1Password, wherever it is from.
    OnePassword,
    /// Software, with that app chosen.
    GetOnePassword,
    /// Control Panel, at the page with the repository.
    Git,
}

/// Opens another app. If that doesn't work, the main window says why.
pub fn app(cx: &mut Cx<Msg>, app: OtherApp) {
    cx.sender().send(Msg::App(app));
}

/// Puts a new password into the entry that is being changed. If there is none, a new login begins with it.
pub fn hand_over(cx: &mut Cx<Msg>, password: Secret) {
    cx.sender().send(Msg::Made(password));
}

/// Puts something secret on the clipboard for a minute. The main window holds it, so it stays there when the part closes, and goes with the
/// lock. `what` is what it is, for people: `New password`.
pub fn copy(cx: &mut Cx<Msg>, what: &str, secret: Secret) {
    cx.sender().send(Msg::Copied {
        what: what.into(),
        secret,
    });
}

/// The window for this page, if it has one of its own.
pub fn open(page: Page) -> Option<Box<dyn Part>> {
    match page {
        Page::Unlock => crate::unlock::open(),
        Page::Computers => crate::computers::open(),
        Page::Words => crate::words::open(),
        Page::Import => crate::import::open(),
        Page::Export => crate::export::open(),
        Page::Generator => crate::generator::open(),
        Page::MoveIn => crate::move_in::open(),
        Page::OnePassword => crate::one_password::open(),
        Page::PutBack => crate::back::open(),
        Page::Items | Page::Allowed | Page::Log | Page::ToLookAt | Page::Deleted => None,
    }
}
