//! The wizard: which page is open, and what happens on it. `pages.rs` says how they look.

use crate::computer::{Computer, Help};
use crate::fetch::{Failed, News, Progress};
use crate::power::Consent;
use crate::stop::Stop;
use crate::without::USB_PAGE;
use crate::work::{Ended, Stage, Work};
use doma_toolkit::*;
use std::path::PathBuf;
use std::sync::Arc;

/// Its ID is also the name of its entry in the menu of other desktops.
pub const APP: AppInfo = AppInfo {
    id: "doma-try",
    name: "Try Doma",
};
pub const MAIN: &str = "main";
/// The question before a restart into the settings of the firmware.
pub const SETTINGS: &str = "settings";

pub mod ids {
    pub const BACK: &str = "try.back";
    pub const NEXT: &str = "try.next";
    pub const CANCEL: &str = "try.cancel";
    /// The last button of all. `Return` doesn't press it.
    pub const START: &str = "try.start";
    pub const HELP: &str = "try.help";
    pub const AGAIN: &str = "try.again";
    pub const SAVED: &str = "try.saved";
    pub const BAR: &str = "try.bar";
    pub const STATUS: &str = "try.status";
    pub const TITLE: &str = "try.title";
    pub const WHY: &str = "try.why";
    pub const RESTART: &str = "try.settings.restart";
    pub const NOT_YET: &str = "try.settings.not-yet";
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// What happens.
    First,
    Computer,
    Download,
    Save,
    Ready,
    Starting,
    /// It didn't start.
    Failed,
}

/// What there is of the image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Download {
    Nothing,
    Arriving(Progress),
    Checking,
    There(PathBuf),
    Failed(String),
}

pub enum Msg {
    Looked(Computer),
    LastTime(Option<String>),
    News(News),
    Fetched(Result<PathBuf, Failed>),
    Stage(Stage),
    Ended(Ended),
    /// What couldn't be opened or done.
    Done(Result<(), String>),
}

pub struct Try {
    pub(crate) work: Arc<dyn Work>,
    /// Not on Doma's own desktop, which draws the frames of all windows.
    pub(crate) own_frame: bool,
    pub(crate) page: Page,
    /// `None` until this computer was looked at.
    pub(crate) computer: Option<Computer>,
    pub(crate) download: Download,
    pub(crate) has_saved: bool,
    pub(crate) stage: Stage,
    pub(crate) why: String,
    /// What a button on the second page couldn't do.
    pub(crate) trouble: Option<String>,
    pub(crate) asks_restart: bool,
    fetching: Stop,
    starting: Option<Stop>,
}

impl Try {
    pub fn new(work: Arc<dyn Work>, own_frame: bool, cx: &mut Cx<Msg>) -> Try {
        let own = work.clone();
        cx.work(move || Msg::LastTime(own.last_time()));
        let app = Try {
            work,
            own_frame,
            page: Page::First,
            computer: None,
            download: Download::Nothing,
            has_saved: false,
            stage: Stage::Password,
            why: String::new(),
            trouble: None,
            asks_restart: false,
            fetching: Stop::default(),
            starting: None,
        };
        app.look(cx);
        app
    }

    pub fn page(&self) -> Page {
        self.page
    }

    fn look(&self, cx: &mut Cx<Msg>) {
        let work = self.work.clone();
        cx.work(move || Msg::Looked(work.look()));
    }

    /// Whether **Next** goes on from here.
    pub(crate) fn can_go_on(&self) -> bool {
        match self.page {
            Page::First => true,
            Page::Computer => self.computer.as_ref().is_some_and(|computer| {
                crate::computer::obstacles(computer, self.work.image()).is_empty()
            }),
            Page::Download => matches!(self.download, Download::There(_)),
            Page::Save => self.has_saved,
            Page::Ready | Page::Starting | Page::Failed => false,
        }
    }

    fn next(&mut self, cx: &mut Cx<Msg>) {
        if !self.can_go_on() {
            return;
        }
        self.page = match self.page {
            Page::First => {
                // Something may be different since it was opened, such as programs that are closed now.
                self.look_again(cx);
                Page::Computer
            }
            Page::Computer => {
                self.fetch(cx);
                Page::Download
            }
            Page::Download => Page::Save,
            Page::Save => Page::Ready,
            page => page,
        };
    }

    fn back(&mut self) {
        self.page = match self.page {
            Page::Computer => Page::First,
            // The download goes on meanwhile.
            Page::Download => Page::Computer,
            Page::Save => Page::Download,
            Page::Ready => Page::Save,
            Page::Failed if self.has_saved => {
                // Somebody may work on before they try again.
                self.has_saved = false;
                Page::Computer
            }
            // It was the last time that failed, before this window was opened.
            Page::Failed => Page::First,
            page => page,
        };
    }

    fn look_again(&mut self, cx: &mut Cx<Msg>) {
        self.trouble = None;
        self.computer = None;
        self.look(cx);
    }

    fn fetch(&mut self, cx: &mut Cx<Msg>) {
        if !matches!(self.download, Download::Nothing | Download::Failed(_)) {
            return;
        }
        self.download = Download::Arriving(Progress {
            have: 0,
            size: self.work.image().size,
            left: None,
        });
        self.fetching = Stop::default();
        let (work, stop) = (self.work.clone(), self.fetching.clone());
        cx.work_with(move |sender| {
            let done = work.fetch(&stop, &mut |news| sender.send(Msg::News(news)));
            sender.send(Msg::Fetched(done));
        });
    }

    /// The only place that starts Doma: after the tick, and after a click on the button that says so.
    fn start(&mut self, cx: &mut Cx<Msg>) {
        let (Page::Ready, Download::There(image), Some(yes)) = (
            self.page,
            &self.download,
            Consent::given(self.has_saved, true),
        ) else {
            return;
        };
        let stop = Stop::default();
        self.starting = Some(stop.clone());
        self.page = Page::Starting;
        self.stage = Stage::Password;
        let (work, image) = (self.work.clone(), image.clone());
        cx.work_with(move |sender| {
            let say = &mut |stage| sender.send(Msg::Stage(stage));
            sender.send(Msg::Ended(work.start(yes, &image, &stop, say)));
        });
    }

    /// Whether starting can still be stopped.
    pub(crate) fn can_cancel(&self) -> bool {
        self.page != Page::Starting
            || self.stage != Stage::Starting
                && self
                    .starting
                    .as_ref()
                    .is_some_and(|stop| !stop.is_stopped())
    }

    fn cancel(&mut self, cx: &mut Cx<Msg>) {
        match &self.starting {
            // The window closes once everything is as it was.
            Some(stop) if self.page == Page::Starting && !stop.is_stopped() => stop.now(),
            _ => {
                self.fetching.now();
                cx.quit();
            }
        }
    }

    fn help(&mut self, cx: &mut Cx<Msg>) {
        let Some(computer) = &self.computer else {
            return;
        };
        let obstacles = crate::computer::obstacles(computer, self.work.image());
        self.trouble = None;
        match obstacles.first().and_then(|first| first.help) {
            Some(Help::Settings) => self.asks_restart = true,
            Some(Help::UsbDrive) => {
                let work = self.work.clone();
                cx.work(move || Msg::Done(work.open(USB_PAGE)));
            }
            Some(Help::LookAgain) => self.look_again(cx),
            None => {}
        }
    }

    fn restart_into_settings(&mut self, cx: &mut Cx<Msg>) {
        self.asks_restart = false;
        // The question says that work should be saved first, and this is the answer to it.
        let Some(yes) = Consent::given(true, true) else {
            return;
        };
        let work = self.work.clone();
        cx.work(move || Msg::Done(work.restart_into_settings(yes)));
    }
}

impl App for Try {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        let mut windows = vec![crate::pages::main_window(self.own_frame)];
        if self.asks_restart {
            let question = WindowSpec::alert(SETTINGS, APP.name, MAIN);
            windows.push(question.icon("doma").own_frame(self.own_frame));
        }
        windows
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        crate::pages::view(self, window, cx)
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        // Signing out closes all windows, and this one can be the first. Only the person can cancel: by the button, or by the x
        // in the frame.
        let by_desktop = event.id.is_empty();
        if by_desktop
            && matches!(event.what, What::Close)
            && self.page == Page::Starting
            && self.stage == Stage::SigningOut
        {
            cx.quit();
            return;
        }
        let Some(event) = use_own_frame(event, cx) else {
            return;
        };
        match (event.id.as_str(), event.what) {
            ("", What::Close | What::Cancel) if event.window == SETTINGS => {
                self.asks_restart = false;
            }
            ("", What::Close) | (ids::CANCEL, What::Activate) => self.cancel(cx),
            (ids::NEXT, What::Activate) => self.next(cx),
            (ids::BACK, What::Activate) => self.back(),
            (ids::START, What::Activate) => self.start(cx),
            (ids::SAVED, What::Change(Value::Bool(saved))) => self.has_saved = saved,
            (ids::AGAIN, What::Activate) => self.fetch(cx),
            (ids::HELP, What::Activate) => self.help(cx),
            (ids::RESTART, What::Activate) => self.restart_into_settings(cx),
            (ids::NOT_YET, What::Activate) => self.asks_restart = false,
            _ => {}
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::Looked(computer) => self.computer = Some(computer),
            Msg::LastTime(why) => {
                if let Some(why) = why.filter(|_| self.page == Page::First) {
                    (self.page, self.why) = (Page::Failed, why);
                }
            }
            Msg::News(News::Arriving(progress)) => self.download = Download::Arriving(progress),
            Msg::News(News::Checking) => self.download = Download::Checking,
            Msg::Fetched(Ok(image)) => {
                self.download = Download::There(image);
                // Somebody may be working in another window.
                cx.ring(MAIN);
            }
            Msg::Fetched(Err(Failed::Stopped)) => self.download = Download::Nothing,
            Msg::Fetched(Err(Failed::Because(why))) => self.download = Download::Failed(why),
            Msg::Stage(stage) => self.stage = stage,
            Msg::Ended(ended) => {
                let stopped = self.starting.take().is_some_and(|stop| stop.is_stopped());
                match ended {
                    // Nothing is left to do but to be closed like all other windows.
                    Ended::Started => self.stage = Stage::Starting,
                    Ended::Stopped if stopped => cx.quit(),
                    Ended::Stopped => self.page = Page::Ready,
                    Ended::Failed(why) => {
                        (self.page, self.why) = (Page::Failed, why);
                        // Perhaps the image was changed. On the way back here it is looked at again, and downloaded if it was.
                        self.download = Download::Nothing;
                    }
                }
            }
            Msg::Done(done) => self.trouble = done.err(),
        }
    }
}
