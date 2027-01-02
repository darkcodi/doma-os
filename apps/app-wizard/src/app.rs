//! What the wizard knows, and what a click does.

use crate::outside::{End, Here, Outside, Task};
use crate::view;
use doma_bus::types::{FileInstalled, FileLook, FileOptions};
use doma_downloads::origin::is_address;
use doma_toolkit::*;
use std::time::Duration;

pub const APP: AppInfo = AppInfo {
    id: "app-wizard",
    name: "Install an App",
};

/// Nobody types for so long in the middle of an address.
pub const TYPED: Duration = Duration::from_millis(600);
/// How long a service may take to stop something before the wizard ends anyway.
pub const PATIENCE: Duration = Duration::from_secs(3);

pub enum Msg {
    /// How far a task is: its turn, what it does, and percent.
    Goes(u64, String, Option<u8>),
    Ended(u64, End),
    /// Typing may be over.
    Typed(u64),
    Token(String),
    Opened(Result<(), String>),
    /// Nobody has said that it is stopped.
    Late,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// The file is being looked at.
    Reading,
    /// What the file is, and whether it goes into the profile. Also for an update, and for an app that is there already.
    Ask,
    Installing,
    Failed(Step),
    Ready,
}

/// What didn't work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Read,
    Install,
    Open,
}

/// What is known about the address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    /// There is nothing to compare, or not yet.
    Nothing,
    Runs,
    Same,
    /// It isn't an address for a profile.
    Odd,
    /// Another file is there, or nobody answers. The service says which.
    Not(String),
}

pub struct AppWizard {
    outside: Box<dyn Outside>,
    /// Its whole path.
    file: String,
    pub(crate) page: Page,
    pub(crate) look: Option<FileLook>,
    /// Whether it goes into the profile.
    pub(crate) add: bool,
    pub(crate) address: String,
    pub(crate) check: Check,
    /// The task that counts. Whatever another one says comes too late.
    turn: u64,
    /// What goes on, and percent.
    pub(crate) says: (String, Option<u8>),
    /// **Cancel** was clicked while something went on.
    pub(crate) stops: bool,
    pub(crate) trouble: String,
    /// The app, once it is there.
    id: Option<String>,
    /// Whether **Finish** opens it.
    pub(crate) open: bool,
    /// The session is opening it.
    pub(crate) opens: bool,
    /// The window is gone, and only the last task still has to hear that it isn't wanted.
    leaves: bool,
}

impl AppWizard {
    pub fn new(start: Start, cx: &mut Cx<Msg>) -> AppWizard {
        AppWizard::with(Here::default(), start, cx)
    }

    /// With another computer, for tests.
    pub fn with(outside: impl Outside, start: Start, cx: &mut Cx<Msg>) -> AppWizard {
        let mut app = AppWizard {
            outside: Box::new(outside),
            file: start.args.into_iter().next().unwrap_or_default(),
            page: Page::Reading,
            look: None,
            add: false,
            address: String::new(),
            check: Check::Nothing,
            turn: 0,
            says: (String::new(), None),
            stops: false,
            trouble: String::new(),
            id: None,
            open: true,
            opens: false,
            leaves: false,
        };
        app.read(cx);
        app
    }

    /// The name of the file, without its folder.
    pub(crate) fn file(&self) -> &str {
        self.file.rsplit('/').next().unwrap_or_default()
    }

    pub(crate) fn installed(&self) -> Option<&FileInstalled> {
        self.look.as_ref()?.installed.as_ref()
    }

    /// Exactly this file is installed.
    pub(crate) fn is_here(&self) -> bool {
        self.installed().is_some_and(|there| there.same)
    }

    /// There is nothing left to do but to open it.
    pub(crate) fn is_all_done(&self) -> bool {
        self.is_here() && self.installed().is_some_and(|it| it.address.is_some())
    }

    /// The computers of the address in the profile and of the new one, if they are different.
    pub(crate) fn other_site(&self) -> Option<(String, String)> {
        let old = host(self.installed()?.address.as_deref()?)?;
        let new = host(&self.address)?;
        (self.add && is_address(&self.address) && old != new).then_some((old, new))
    }

    pub(crate) fn can_go_on(&self) -> bool {
        !self.add || self.check == Check::Same
    }

    fn start(&mut self, task: Task, cx: &mut Cx<Msg>) {
        self.turn += 1;
        self.says = (String::new(), None);
        self.outside.start(self.turn, self.file.clone(), task, cx);
    }

    fn read(&mut self, cx: &mut Cx<Msg>) {
        self.page = Page::Reading;
        self.start(Task::Look, cx);
    }

    /// Compares the file with the one at the address, if there is something to compare.
    fn compare(&mut self, cx: &mut Cx<Msg>) {
        self.forget_check();
        if !self.add || self.address.is_empty() {
            return;
        }
        if !is_address(&self.address) {
            self.check = Check::Odd;
            return;
        }
        self.check = Check::Runs;
        self.start(Task::Compare(self.address.clone()), cx);
    }

    /// An answer about another address is none.
    fn forget_check(&mut self) {
        if self.check == Check::Runs {
            self.outside.stop();
        }
        self.turn += 1;
        self.check = Check::Nothing;
    }

    fn install(&mut self, cx: &mut Cx<Msg>) {
        let options = FileOptions {
            address: self.add.then(|| self.address.clone()),
            replaces: self.installed().map(|there| there.id.clone()),
        };
        self.page = Page::Installing;
        self.start(Task::Install(options), cx);
    }

    fn open_it(&mut self, cx: &mut Cx<Msg>) {
        self.opens = true;
        cx.activation_token(Msg::Token);
    }

    /// **Next**, whatever it is called on this page.
    fn go_on(&mut self, cx: &mut Cx<Msg>) {
        match self.page {
            Page::Ask if self.is_here() && !self.add => {
                self.id = self.installed().map(|there| there.id.clone());
                self.open_it(cx);
            }
            Page::Ask if self.can_go_on() => self.install(cx),
            Page::Ready if self.open => self.open_it(cx),
            Page::Ready => cx.quit(),
            Page::Failed(Step::Read) => self.read(cx),
            Page::Failed(Step::Install) => self.install(cx),
            Page::Failed(Step::Open) => self.open_it(cx),
            Page::Ask | Page::Reading | Page::Installing => {}
        }
    }

    /// **Cancel**, and closing the window.
    fn leave(&mut self, cx: &mut Cx<Msg>) {
        match self.page {
            // It ends with what the service says, because it may be too late to stop it.
            Page::Installing => {
                if !self.stops {
                    self.stops = true;
                    self.outside.stop();
                }
            }
            Page::Reading => self.stop_and_go(cx),
            Page::Ask if self.check == Check::Runs => self.stop_and_go(cx),
            _ => cx.quit(),
        }
    }

    fn stop_and_go(&mut self, cx: &mut Cx<Msg>) {
        self.leaves = true;
        self.outside.stop();
        cx.after(PATIENCE, Msg::Late);
    }

    fn looked(&mut self, look: FileLook, cx: &mut Cx<Msg>) {
        self.page = Page::Ask;
        self.address = look
            .address
            .clone()
            .filter(|address| is_address(address))
            .unwrap_or_default();
        self.look = Some(look);
        self.add = !self.address.is_empty() && !self.is_all_done();
        self.compare(cx);
    }

    fn failed(&mut self, step: Step, why: String) {
        self.trouble = why;
        self.page = Page::Failed(step);
    }

    fn ended(&mut self, end: End, cx: &mut Cx<Msg>) {
        if self.leaves {
            return cx.quit();
        }
        match (self.page, end) {
            (Page::Reading, End::Done(result)) => match serde_json::from_value(result) {
                Ok(look) => self.looked(look, cx),
                Err(error) => {
                    tracing::error!(%error, "what the file is");
                    self.failed(Step::Read, "Doma doesn't understand what it found.".into());
                }
            },
            (Page::Reading, End::Failed(why)) => self.failed(Step::Read, why),
            (Page::Ask, End::Done(result)) => {
                self.check = match result["same"].as_bool() {
                    Some(true) => Check::Same,
                    _ => Check::Not("Another file is there.".into()),
                };
            }
            (Page::Ask, End::Failed(why)) => self.check = Check::Not(why),
            (Page::Installing, End::Done(result)) => {
                self.id = result["id"].as_str().map(str::to_owned);
                self.open = self.id.is_some();
                self.stops = false;
                self.page = Page::Ready;
            }
            (Page::Installing, End::Failed(_)) if self.stops => cx.quit(),
            (Page::Installing, End::Failed(why)) => self.failed(Step::Install, why),
            (Page::Installing | Page::Reading, End::Cancelled) => cx.quit(),
            (Page::Ask, End::Cancelled) => self.check = Check::Not("It was stopped.".into()),
            (Page::Ready | Page::Failed(_), _) => {}
        }
    }
}

/// The name of the computer in an address.
pub(crate) fn host(address: &str) -> Option<String> {
    let rest = address.strip_prefix("https://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    let host = host.strip_suffix(":443").unwrap_or(host);
    Some(host.trim_end_matches('.').to_lowercase())
}

impl App for AppWizard {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        match self.leaves {
            true => Vec::new(),
            false => vec![view::spec()],
        }
    }

    fn stays_without_windows(&self) -> bool {
        self.leaves
    }

    fn view(&self, _: &str, _: &ViewCx) -> View {
        view::page(self)
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        match (event.id.as_str(), event.what) {
            ("", What::Close | What::Cancel) | ("wizard.cancel", What::Activate) => self.leave(cx),
            _ if self.opens => {}
            ("wizard.next", What::Activate) => self.go_on(cx),
            ("wizard.back", What::Activate) if self.page == Page::Failed(Step::Install) => {
                self.page = Page::Ask;
            }
            ("wizard.add", What::Change(Value::Bool(on))) => {
                self.add = on;
                self.compare(cx);
                if on && self.address.is_empty() {
                    cx.focus(view::MAIN, "wizard.address");
                }
            }
            ("wizard.address", What::Change(Value::Text(text))) => {
                // Copying often takes a line break along.
                let text = text.trim().to_owned();
                if text != self.address {
                    self.address = text;
                    self.forget_check();
                    cx.after(TYPED, Msg::Typed(self.turn));
                }
            }
            ("wizard.again", What::Activate) => self.compare(cx),
            ("wizard.open", What::Change(Value::Bool(on))) => self.open = on,
            _ => {}
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::Goes(turn, text, percent) if turn == self.turn => self.says = (text, percent),
            Msg::Ended(turn, end) if turn == self.turn => self.ended(end, cx),
            Msg::Typed(turn) if turn == self.turn && self.page == Page::Ask => self.compare(cx),
            Msg::Token(token) => {
                let id = self.id.clone().unwrap_or_default();
                self.outside.open(id, token, cx);
            }
            Msg::Opened(Ok(())) => cx.quit(),
            Msg::Opened(Err(why)) => {
                self.opens = false;
                self.failed(Step::Open, why);
            }
            Msg::Late => cx.quit(),
            Msg::Goes(..) | Msg::Ended(..) | Msg::Typed(_) => {}
        }
    }
}
