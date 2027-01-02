//! What a page of Control Panel is: its state, what it does with it, and what that looks like.
//!
//! A page never waits. A click calls one of its own methods, and that method puts work into a [`Cx`]: a question to a
//! program, a change of the profile, a moment to wait for. The answer comes back as a message. Between the two the
//! page shows what it knows, and says what it is waiting for.
//!
//! So a page needs no window to be tested. [`crate::testing::Bench`] runs one against fakes that answer late, refuse
//! or vanish.
//!
//! The profile is not a page's business. [`Desk`] holds it for all of them: what this computer is set to, and what was
//! clicked but isn't confirmed yet. A page reads it from the [`Desk`] it is given and changes it with [`Cx::apply`].

use crate::desk::Desk;
use crate::service::Fault;
use doma_profile::Change;
use doma_toolkit::{Event, MenuItem, View, ViewCx, WindowSpec};
use serde_json::Value;
use std::any::Any;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use zeroize::Zeroizing;

/// Something that runs beside the window until it is done.
pub type Work = Pin<Box<dyn Future<Output = ()> + Send>>;

/// One page: Wi-Fi, Appearance, Git.
///
/// The methods here are called by the frame around the pages. What a person can do on a page are methods of its own,
/// such as `connect`, which [`Page::event`] calls. The logic can be tested without the second half.
pub trait Page: 'static {
    /// What work reports when it gets somewhere.
    type Msg: Send + 'static;

    /// The page's name in control IDs and addresses: `wifi` in `settings.page.wifi` and `doma:settings/wifi`.
    fn key(&self) -> &'static str;

    /// The window of the page opens. The time to ask for what it shows, and to start watching.
    fn show(&mut self, desk: &Desk, cx: &mut Cx<Self::Msg>);

    /// The window is about to close. The moment to save what was typed and has no button of its own. If the change is
    /// refused, the window stays open. Otherwise [`Page::hide`] comes next.
    fn leave(&mut self, _desk: &Desk, _cx: &mut Cx<Self::Msg>) {}

    /// This tab is the one that shows now. Comes after [`Page::show`], and again whenever somebody picks one.
    fn turned(&mut self, _tab: usize, _desk: &Desk, _cx: &mut Cx<Self::Msg>) {}

    /// The window has closed. A page out of sight does nothing: stop watching here, by dropping what [`Cx::watch`]
    /// returned. When the window opens again, it is a new one.
    fn hide(&mut self) {}

    /// The profile, or what is known about the computers, is different now. Only called while the window of the page
    /// is open. Later, it gets [`Page::show`].
    fn desk_changed(&mut self, _desk: &Desk, _cx: &mut Cx<Self::Msg>) {}

    /// Work has something to say. It can be late: the page may have moved on since it asked.
    fn message(&mut self, message: Self::Msg, desk: &Desk, cx: &mut Cx<Self::Msg>);

    /// Search or another program asks for one place on this page, by the last part of a control's ID:
    /// `night-light` in `doma:settings/display/night-light`. Called after [`Page::show`]. Returns the ID of the
    /// control that gets the focus, or `None` if there is no such place.
    fn go_to(&mut self, _place: &str, _desk: &Desk, _cx: &mut Cx<Self::Msg>) -> Option<String> {
        None
    }

    /// What should still be there after Control Panel has started again, such as a form that is half filled in. Never a
    /// password.
    fn save(&self) -> Value {
        Value::Null
    }

    /// Takes back what [`Page::save`] returned, maybe from another version of Doma. Ignores what it can't read.
    fn restore(&mut self, _saved: &Value) {}

    // What it looks like.

    /// Whether `Esc` takes something back in this field, which happens with [`What::Cancel`](doma_toolkit::What::Cancel).
    /// Otherwise `Esc` closes the window.
    fn takes_back(&self, _id: &str, _desk: &Desk) -> bool {
        false
    }

    /// The names of its tabs. A page with one tab needs no name for it, and one without any stands on the window itself.
    fn tabs(&self, _desk: &Desk) -> &'static [&'static str] {
        &["General"]
    }

    /// Whether nothing in its window belongs to the profile. Such a window says nothing about commits, and one without tabs
    /// uses all of its room.
    fn stands_alone(&self) -> bool {
        false
    }

    /// Whether the page is a window. One that isn't only has those of [`Page::windows`], one for each app for example, and is over
    /// with the last of them.
    fn has_window(&self) -> bool {
        true
    }

    /// Buttons at the left of **Close**.
    fn foot(&self, _desk: &Desk) -> Vec<View> {
        Vec::new()
    }

    /// The tab with a place for [`Page::go_to`].
    fn tab_of(&self, _place: &str, _desk: &Desk) -> usize {
        0
    }

    /// What the page shows. The window puts it onto a tab, with the paddings and the gap of the design (`size.settings`),
    /// so this is a [`column`](doma_toolkit::column) of the page's parts.
    fn view(&self, _desk: &Desk, _cx: &ViewCx) -> View {
        View::new()
    }

    /// The same for a page with several tabs.
    fn view_of(&self, _tab: usize, desk: &Desk, cx: &ViewCx) -> View {
        self.view(desk, cx)
    }

    /// One of the page's controls was used, in its window or in another one that it has opened.
    fn event(&mut self, _event: &Event, _desk: &Desk, _cx: &mut Cx<Self::Msg>) {}

    /// The menu of a control made with [`View::with_menu`] or of a drop-down.
    fn menu(&self, _id: &str, _desk: &Desk) -> Vec<MenuItem> {
        Vec::new()
    }

    /// Windows that it opens itself, such as a question. Their keys begin with the key of the page, `display.layout`, and
    /// [`WINDOW`] is their parent. They close with the window of the page.
    fn windows(&self, _desk: &Desk) -> Vec<WindowSpec> {
        Vec::new()
    }

    /// Whether its window can't close now, because something that it has asked needs an answer first.
    fn waits_for_answer(&self) -> bool {
        false
    }

    /// What one of its own windows shows.
    fn window_view(&self, _window: &str, _desk: &Desk, _cx: &ViewCx) -> View {
        View::new()
    }

    /// The row of a list that has this name, so that a test finds one that is out of sight.
    fn row_of(&self, _list: &str, _name: &str, _desk: &Desk) -> Option<usize> {
        None
    }
}

/// What a page calls its own window, as the parent of another one. The frame puts the key of the page there.
pub const WINDOW: &str = "page";

/// Where answers go. It can be cloned and moved into other threads.
pub struct Sender<M>(Arc<dyn Fn(M) + Send + Sync>);

impl<M> Clone for Sender<M> {
    fn clone(&self) -> Self {
        Sender(self.0.clone())
    }
}

impl<M> Sender<M> {
    pub fn new(send: impl Fn(M) + Send + Sync + 'static) -> Self {
        Sender(Arc::new(send))
    }

    pub fn send(&self, message: M) {
        (self.0)(message)
    }
}

/// Goes on for as long as this value exists. Drop it to stop.
#[derive(Debug)]
pub struct Watch {
    _stop: tokio::sync::oneshot::Sender<()>,
}

/// What a page or the frame wants done, in the order it asked.
pub enum Wish<M> {
    /// An answer that takes its time, without a thread for it.
    Ask(Pin<Box<dyn Future<Output = M> + Send>>),
    /// Runs beside the window and has no end of its own.
    Watch(Work),
    /// Blocks, so it needs a thread of its own: reading many files, making a key.
    Block(Box<dyn FnOnce() -> M + Send>),
    /// The message comes back after this long.
    After(Duration, M),
    /// Changes the profile, all of them or none. Whoever wants to know how it went is told.
    Apply(Vec<Change>, Option<Sender<Result<(), Fault>>>),
    /// Opens an app, or shows it if it is running. The files are paths or `doma:` addresses.
    Open { app: String, files: Vec<String> },
    /// Goes to a place in Control Panel, by its address.
    Go(String),
    /// Brings a window to the front.
    Raise(String),
    /// Something didn't work. The window says so.
    Report(Fault),
    /// Puts text on the clipboard.
    Copy(String),
    /// Lends private text to the clipboard, which has it only for as long as the page does.
    CopyPrivate(Arc<Zeroizing<String>>),
    /// Gives a control the keyboard focus, and brings it into sight.
    Focus { window: String, id: String },
    /// Opens the menu of a control.
    Menu { window: String, id: String },
    /// Scrolls a list until this row shows.
    Reveal {
        window: String,
        list: String,
        row: usize,
    },
}

/// What a page can ask for while it handles something.
pub struct Cx<M> {
    sender: Sender<M>,
    wishes: Vec<Wish<M>>,
}

impl<M: Send + 'static> Cx<M> {
    pub fn new(sender: Sender<M>) -> Self {
        Cx {
            sender,
            wishes: Vec::new(),
        }
    }

    /// Asks a program for something. The answer comes back as a message.
    pub fn ask(&mut self, work: impl Future<Output = M> + Send + 'static) {
        self.wishes.push(Wish::Ask(Box::pin(work)));
    }

    /// Runs something that reports more than once, such as the list of networks nearby, until the result is dropped.
    #[must_use = "watching stops when this is dropped"]
    pub fn watch<F>(&mut self, work: impl FnOnce(Sender<M>) -> F) -> Watch
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let work = work(self.sender.clone());
        self.wishes.push(Wish::Watch(Box::pin(async move {
            tokio::select! {
                biased;
                _ = stopped => {}
                _ = work => {}
            }
        })));
        Watch { _stop: stop }
    }

    /// Runs something slow that isn't `async`, on a thread of its own.
    pub fn block(&mut self, work: impl FnOnce() -> M + Send + 'static) {
        self.wishes.push(Wish::Block(Box::new(work)));
    }

    /// For countdowns. There is no way to cancel one: count the rounds, and ignore a message from an earlier one.
    pub fn after(&mut self, wait: Duration, message: M) {
        self.wishes.push(Wish::After(wait, message));
    }

    /// Changes the profile. The [`Desk`] shows the new values at once. If the profile service refuses them, it shows
    /// the old ones again and says why. They count for [`Desk::this_computer`].
    pub fn apply(&mut self, changes: Vec<Change>) {
        if !changes.is_empty() {
            self.wishes.push(Wish::Apply(changes, None));
        }
    }

    /// The same, for a page that shows a refusal in its own place, such as below the field with the name. Nobody else
    /// shows it then.
    pub fn apply_then(
        &mut self,
        changes: Vec<Change>,
        then: impl Fn(Result<(), Fault>) -> M + Send + Sync + 'static,
    ) {
        let sender = self.sender.clone();
        let tell = Sender::new(move |result| sender.send(then(result)));
        self.wishes.push(Wish::Apply(changes, Some(tell)));
    }

    pub fn open(&mut self, app: impl Into<String>, files: Vec<String>) {
        self.wishes.push(Wish::Open {
            app: app.into(),
            files,
        });
    }

    /// Says that something didn't work which has no place of its own on the page.
    pub fn report(&mut self, fault: Fault) {
        self.wishes.push(Wish::Report(fault));
    }

    pub fn copy(&mut self, text: impl Into<String>) {
        self.wishes.push(Wish::Copy(text.into()));
    }

    /// For a password and the like. The clipboard has it until the page lets go of it, and clipboard managers hear that it
    /// is a secret.
    pub fn copy_private(&mut self, text: &Arc<Zeroizing<String>>) {
        self.wishes.push(Wish::CopyPrivate(text.clone()));
    }

    /// `id` is the whole ID, such as `settings.shortcut.keys`.
    pub fn focus(&mut self, id: impl Into<String>) {
        self.focus_in(WINDOW, id);
    }

    /// The same in one of the page's own windows.
    pub fn focus_in(&mut self, window: impl Into<String>, id: impl Into<String>) {
        self.wishes.push(Wish::Focus {
            window: window.into(),
            id: id.into(),
        });
    }

    pub fn open_menu(&mut self, id: impl Into<String>) {
        self.wishes.push(Wish::Menu {
            window: WINDOW.into(),
            id: id.into(),
        });
    }

    pub fn reveal(&mut self, list: impl Into<String>, row: usize) {
        self.reveal_in(WINDOW, list, row);
    }

    pub fn reveal_in(&mut self, window: impl Into<String>, list: impl Into<String>, row: usize) {
        self.wishes.push(Wish::Reveal {
            window: window.into(),
            list: list.into(),
            row,
        });
    }

    /// Any wish, as it is.
    pub fn wish(&mut self, wish: Wish<M>) {
        self.wishes.push(wish);
    }

    pub fn sender(&self) -> Sender<M> {
        self.sender.clone()
    }

    pub fn into_wishes(self) -> Vec<Wish<M>> {
        self.wishes
    }

    /// Runs something with a context for other messages, and turns those into ours.
    pub fn within<N: Send + 'static, R>(
        &mut self,
        wrap: impl Fn(N) -> M + Send + Sync + 'static,
        run: impl FnOnce(&mut Cx<N>) -> R,
    ) -> R {
        let wrap = Arc::new(wrap);
        let (sender, wrapped) = (self.sender.clone(), wrap.clone());
        let mut inner = Cx::new(Sender::new(move |message| sender.send(wrapped(message))));
        let result = run(&mut inner);
        for wish in inner.wishes {
            self.wishes.push(match wish {
                Wish::Ask(work) => {
                    let wrap = wrap.clone();
                    Wish::Ask(Box::pin(async move { wrap(work.await) }))
                }
                Wish::Watch(work) => Wish::Watch(work),
                Wish::Block(work) => {
                    let wrap = wrap.clone();
                    Wish::Block(Box::new(move || wrap(work())))
                }
                Wish::After(wait, message) => Wish::After(wait, wrap(message)),
                Wish::Apply(changes, tell) => Wish::Apply(changes, tell),
                Wish::Open { app, files } => Wish::Open { app, files },
                Wish::Go(address) => Wish::Go(address),
                Wish::Raise(window) => Wish::Raise(window),
                Wish::Report(fault) => Wish::Report(fault),
                Wish::Copy(text) => Wish::Copy(text),
                Wish::CopyPrivate(text) => Wish::CopyPrivate(text),
                Wish::Focus { window, id } => Wish::Focus { window, id },
                Wish::Menu { window, id } => Wish::Menu { window, id },
                Wish::Reveal { window, list, row } => Wish::Reveal { window, list, row },
            });
        }
        result
    }
}

/// Tells the answer to the last question from those to earlier ones.
///
/// ```
/// # use doma_settings::page::Latest;
/// let mut latest = Latest::default();
/// let (first, second) = (latest.next(), latest.next());
/// assert!(!latest.is(first));
/// assert!(latest.is(second));
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Latest(u64);

impl Latest {
    /// For the question that is asked now.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> u64 {
        self.0 += 1;
        self.0
    }

    pub fn is(&self, asked: u64) -> bool {
        self.0 == asked
    }

    /// The number of the last question, for one that belongs to it.
    pub fn asked(&self) -> u64 {
        self.0
    }

    /// Whatever is still on its way is out of date.
    pub fn forget(&mut self) {
        self.0 += 1;
    }
}

/// A message of some page, for the frame, which doesn't need to know what is in it.
pub type AnyMessage = Box<dyn Any + Send>;

/// Any page. The frame holds all of them like this. Every [`Page`] is one already.
pub trait AnyPage: 'static {
    fn key(&self) -> &'static str;
    fn show(&mut self, desk: &Desk, cx: &mut Cx<AnyMessage>);
    fn leave(&mut self, desk: &Desk, cx: &mut Cx<AnyMessage>);
    fn turned(&mut self, tab: usize, desk: &Desk, cx: &mut Cx<AnyMessage>);
    fn hide(&mut self);
    fn desk_changed(&mut self, desk: &Desk, cx: &mut Cx<AnyMessage>);
    fn message(&mut self, message: AnyMessage, desk: &Desk, cx: &mut Cx<AnyMessage>);
    fn go_to(&mut self, place: &str, desk: &Desk, cx: &mut Cx<AnyMessage>) -> Option<String>;
    fn save(&self) -> Value;
    fn restore(&mut self, saved: &Value);
    fn takes_back(&self, id: &str, desk: &Desk) -> bool;
    fn tabs(&self, desk: &Desk) -> &'static [&'static str];
    fn stands_alone(&self) -> bool;
    fn has_window(&self) -> bool;
    fn foot(&self, desk: &Desk) -> Vec<View>;
    fn tab_of(&self, place: &str, desk: &Desk) -> usize;
    fn view_of(&self, tab: usize, desk: &Desk, cx: &ViewCx) -> View;
    fn event(&mut self, event: &Event, desk: &Desk, cx: &mut Cx<AnyMessage>);
    fn menu(&self, id: &str, desk: &Desk) -> Vec<MenuItem>;
    fn windows(&self, desk: &Desk) -> Vec<WindowSpec>;
    fn waits_for_answer(&self) -> bool;
    fn window_view(&self, window: &str, desk: &Desk, cx: &ViewCx) -> View;
    fn row_of(&self, list: &str, name: &str, desk: &Desk) -> Option<usize>;
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

fn boxed<M: Send + 'static>(message: M) -> AnyMessage {
    Box::new(message)
}

impl<P: Page> AnyPage for P {
    fn key(&self) -> &'static str {
        Page::key(self)
    }

    fn show(&mut self, desk: &Desk, cx: &mut Cx<AnyMessage>) {
        cx.within(boxed, |cx| Page::show(self, desk, cx))
    }

    fn leave(&mut self, desk: &Desk, cx: &mut Cx<AnyMessage>) {
        cx.within(boxed, |cx| Page::leave(self, desk, cx))
    }

    fn turned(&mut self, tab: usize, desk: &Desk, cx: &mut Cx<AnyMessage>) {
        cx.within(boxed, |cx| Page::turned(self, tab, desk, cx))
    }

    fn hide(&mut self) {
        Page::hide(self)
    }

    fn desk_changed(&mut self, desk: &Desk, cx: &mut Cx<AnyMessage>) {
        cx.within(boxed, |cx| Page::desk_changed(self, desk, cx))
    }

    fn message(&mut self, message: AnyMessage, desk: &Desk, cx: &mut Cx<AnyMessage>) {
        if let Ok(message) = message.downcast::<P::Msg>() {
            cx.within(boxed, |cx| Page::message(self, *message, desk, cx))
        }
    }

    fn go_to(&mut self, place: &str, desk: &Desk, cx: &mut Cx<AnyMessage>) -> Option<String> {
        cx.within(boxed, |cx| Page::go_to(self, place, desk, cx))
    }

    fn save(&self) -> Value {
        Page::save(self)
    }

    fn restore(&mut self, saved: &Value) {
        Page::restore(self, saved)
    }

    fn takes_back(&self, id: &str, desk: &Desk) -> bool {
        Page::takes_back(self, id, desk)
    }

    fn tabs(&self, desk: &Desk) -> &'static [&'static str] {
        Page::tabs(self, desk)
    }

    fn stands_alone(&self) -> bool {
        Page::stands_alone(self)
    }

    fn has_window(&self) -> bool {
        Page::has_window(self)
    }

    fn foot(&self, desk: &Desk) -> Vec<View> {
        Page::foot(self, desk)
    }

    fn tab_of(&self, place: &str, desk: &Desk) -> usize {
        Page::tab_of(self, place, desk)
    }

    fn view_of(&self, tab: usize, desk: &Desk, cx: &ViewCx) -> View {
        Page::view_of(self, tab, desk, cx)
    }

    fn event(&mut self, event: &Event, desk: &Desk, cx: &mut Cx<AnyMessage>) {
        cx.within(boxed, |cx| Page::event(self, event, desk, cx))
    }

    fn menu(&self, id: &str, desk: &Desk) -> Vec<MenuItem> {
        Page::menu(self, id, desk)
    }

    fn windows(&self, desk: &Desk) -> Vec<WindowSpec> {
        Page::windows(self, desk)
    }

    fn waits_for_answer(&self) -> bool {
        Page::waits_for_answer(self)
    }

    fn window_view(&self, window: &str, desk: &Desk, cx: &ViewCx) -> View {
        Page::window_view(self, window, desk, cx)
    }

    fn row_of(&self, list: &str, name: &str, desk: &Desk) -> Option<usize> {
        Page::row_of(self, list, name, desk)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
