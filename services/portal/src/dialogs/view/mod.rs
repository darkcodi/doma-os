//! Draws the dialogs with Doma's toolkit.
//!
//! One process shows one window, and ends with the answer.

mod files;
mod small;

use super::folder::Disk;
use super::memory::Memory;
use super::share::{self, Kind, Source};
use super::{Answer, Request, access, ids};
use crate::dialogs::access::Access;
use crate::dialogs::share::Share;
use doma_desktop::{ToCompositor, ToProgram, Topic};
use doma_explorer::home::Home;
use doma_toolkit::*;
use files::Files;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

pub const APP: AppInfo = AppInfo {
    id: "portal",
    name: "Dialog",
};

/// The question over a dialog. The dialogs themselves have the names in [`ids`], one each: the toolkit remembers the size of
/// a window by its name, and a short question must not shrink the next file chooser.
const ASK: &str = "question";

/// Finds everything that can be shared right now. It may take a while.
pub type Look = Arc<dyn Fn() -> Vec<Source> + Send + Sync>;

/// What a dialog works with.
pub struct Around {
    pub home: Home,
    pub disk: Arc<dyn Disk>,
    /// Where to remember the folder that an app used last.
    pub memory: Option<PathBuf>,
    pub sources: Look,
}

/// Where the answer ends up.
#[derive(Clone, Default)]
pub struct Decision(Arc<Mutex<Option<Answer>>>);

impl Decision {
    fn set(&self, answer: Answer) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(answer);
    }
    /// What the owner decided. A window that went away without a decision means no.
    pub fn take(&self) -> Answer {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .unwrap_or(Answer::No)
    }
}

pub enum Msg {
    Files(super::chooser::News),
    /// The owner has had time to read the question.
    Ready,
    /// All of these can be shared.
    There(Vec<Source>),
}

enum Shows {
    Files(Box<Files>),
    Access(Access),
    Share(Share, Looking),
}

/// The ID of what hears clicks that come too early.
const CLICKS: &str = "too-early";

/// Hears every click in a window that takes no answer yet, also on a button that is off. Somebody who clicks away in a game goes on
/// clicking when a question comes up below the pointer. `apps/ask` has the same.
#[derive(Debug, Clone, PartialEq)]
struct Clicks;

impl Control for Clicks {
    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        let is_click = matches!(input, Input::Press { .. });
        if is_click {
            cx.tell(What::Part(0));
        }
        is_click
    }
}

/// Asks what can be shared, one time after the other.
struct Looking {
    look: Look,
    running: bool,
    /// Something changed in the meantime.
    once_more: bool,
}

pub struct Dialog {
    what: Shows,
    decision: Decision,
    decided: bool,
    /// Somebody has clicked before anything counts, so the pause runs once more.
    busy: bool,
    /// The window of the app that asks. Those of X11 apps have no name that Wayland knows.
    of: Option<String>,
}

impl Dialog {
    pub fn new(request: Request, around: &Around, decision: Decision, cx: &mut Cx<Msg>) -> Dialog {
        let of = request.asking().window.strip_prefix("wayland:");
        let of = of.filter(|handle| !handle.is_empty()).map(str::to_owned);
        let what = match request {
            Request::Files(request) => Shows::Files(Box::new(Files::new(request, around, cx))),
            Request::Access(request) => {
                cx.after(access::PAUSE, Msg::Ready);
                // Also if the last question ended somewhere else. `Return` must never allow anything by habit.
                cx.focus(ids::access::WINDOW, ids::access::DENY);
                Shows::Access(Access::new(request))
            }
            Request::Share(request) => {
                cx.after(share::SHARE_PAUSE, Msg::Ready);
                cx.focus(ids::share::WINDOW, ids::share::LIST);
                cx.desktop(ToCompositor::Watch {
                    what: vec![Topic::Displays, Topic::Windows],
                });
                let mut looking = Looking {
                    look: around.sources.clone(),
                    running: false,
                    once_more: false,
                };
                looking.again(cx);
                Shows::Share(Share::new(request), looking)
            }
        };
        Dialog {
            what,
            decision,
            decided: false,
            busy: false,
            of,
        }
    }

    fn decide(&mut self, answer: Answer, cx: &mut Cx<Msg>) {
        if !self.decided {
            self.decided = true;
            self.decision.set(answer);
            cx.quit();
        }
    }
}

impl App for Dialog {
    type Msg = Msg;
    const PREFERENCES: &'static str = "dialogs";

    fn preferences(&self) -> serde_json::Value {
        match &self.what {
            Shows::Files(files) => serde_json::json!(files.preferences()),
            _ => serde_json::Value::Null,
        }
    }

    fn set_preferences(&mut self, cx: &mut Cx<Msg>) {
        if let Shows::Files(files) = &mut self.what {
            files.set_preferences(cx);
        }
    }

    fn windows(&self) -> Vec<WindowSpec> {
        if self.decided {
            return Vec::new();
        }
        let mut windows = match &self.what {
            Shows::Files(files) => files.windows(),
            Shows::Access(access) => vec![small::window(&access.title)],
            Shows::Share(share, _) => {
                let window = WindowSpec::new(ids::share::WINDOW, share.title(), 420.0, 330.0);
                vec![window.min_size(340.0, 240.0)]
            }
        };
        // It stays in front of the window that it is about.
        if let (Some(first), Some(of)) = (windows.first_mut(), &self.of) {
            first.of_another = Some(of.clone());
        }
        windows
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        let (mut view, ready) = match &self.what {
            Shows::Files(files) => (files.view(window, cx), files.is_ready()),
            Shows::Access(access) => (small::access(access), access.is_ready()),
            Shows::Share(share, _) => (small::share(share, cx), share.is_ready()),
        };
        if !ready && view.control.is_none() {
            view.control = Some(std::rc::Rc::new(Clicks));
            view = view.id(CLICKS);
        }
        view
    }

    fn menu(&self, _: &str, _: &str) -> Vec<MenuItem> {
        match &self.what {
            Shows::Files(files) => files.menu(),
            _ => Vec::new(),
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        if event.id == CLICKS {
            self.busy = true;
            return;
        }
        let answer = match &mut self.what {
            Shows::Files(files) => files.event(event, cx),
            Shows::Access(access) => {
                small::access_act(access, &event).and_then(|act| access.act(act))
            }
            Shows::Share(share, _) => {
                small::share_act(share, &event).and_then(|act| share.act(act))
            }
        };
        if let Some(answer) = answer {
            self.decide(answer, cx);
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        let busy = matches!(message, Msg::Ready) && std::mem::take(&mut self.busy);
        let answer = match (&mut self.what, message) {
            (Shows::Files(files), Msg::Files(news)) => files.hear(news, cx),
            (Shows::Files(files), Msg::Ready) => {
                files.looked(busy, cx);
                None
            }
            (_, Msg::Ready) if busy => {
                cx.after(access::PAUSE, Msg::Ready);
                None
            }
            (Shows::Access(access), Msg::Ready) => access.act(access::Act::Ready),
            (Shows::Share(share, _), Msg::Ready) => share.act(share::Act::Ready),
            (Shows::Share(share, looking), Msg::There(sources)) => {
                looking.running = false;
                share.there_is(sources);
                if std::mem::take(&mut looking.once_more) {
                    looking.again(cx);
                }
                None
            }
            _ => None,
        };
        if let Some(answer) = answer {
            self.decide(answer, cx);
        }
    }

    /// Something opened, closed or got another name. What of it can be shared, [`Look`] says.
    fn desktop(&mut self, line: &ToProgram, cx: &mut Cx<Msg>) {
        let news = matches!(
            line,
            ToProgram::Displays { .. }
                | ToProgram::Windows { .. }
                | ToProgram::WindowChanged { .. }
                | ToProgram::WindowClosed { .. }
        );
        if let (Shows::Share(_, looking), true) = (&mut self.what, news) {
            looking.again(cx);
        }
    }

    fn row_of(&self, _: &str, list: &str, name: &str) -> Option<usize> {
        match &self.what {
            Shows::Files(files) => files.row_of(list, name),
            Shows::Share(share, _) if list == ids::share::LIST => share
                .sources()
                .iter()
                .position(|source| source.name == name),
            _ => None,
        }
    }
}

impl Looking {
    fn again(&mut self, cx: &mut Cx<Msg>) {
        if self.running {
            self.once_more = true;
            return;
        }
        self.running = true;
        let look = self.look.clone();
        cx.work(move || {
            // A panic in there must not leave the list waiting forever.
            let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| look()));
            Msg::There(found.unwrap_or_default())
        });
    }
}

/// From the compositor, with the names that the service uses later.
fn sources() -> Vec<Source> {
    let found = crate::screen::Screen::connect().and_then(|mut screen| screen.sources());
    let mut sources = found.unwrap_or_else(|why| {
        tracing::error!("nothing can be shared: {why}");
        Vec::new()
    });
    sources.retain(|source| source.kind == Kind::Screen || source.detail != APP.id);
    sources
}

/// `doma-portal dialog`: asks what is on `stdin`, and writes the answer to `stdout`.
pub fn run() -> std::process::ExitCode {
    let request = match super::read_request(std::io::stdin()) {
        Ok(request) => request,
        Err(why) => {
            tracing::error!("{why}");
            return std::process::ExitCode::from(2);
        }
    };
    let Some(home) = std::env::var_os("HOME").map(Home::new) else {
        tracing::error!("there is no home folder");
        return std::process::ExitCode::from(2);
    };
    let decision = Decision::default();
    let own = decision.clone();
    let code = doma_toolkit::run(APP, move |_, cx| {
        let around = Around {
            disk: Arc::new(super::folder::RealDisk::new(home.clone())),
            home: home.clone(),
            memory: Memory::place(),
            sources: Arc::new(sources),
        };
        Dialog::new(request.clone(), &around, own.clone(), cx)
    });
    // If nobody reads the answer any more, there is nobody to tell.
    let _ = super::write_answer(std::io::stdout(), &decision.take());
    code
}
