//! The window: a menu bar, a tab for each shell if there are several, and the questions it asks.

use std::{path::PathBuf, rc::Rc, time::Duration};

use doma_desktop::ToCompositor;
use doma_toolkit::*;

use crate::{
    colors::Palette,
    feed::Call,
    links::{self, Target},
    open::{Ask, Wish},
    pane::Did,
    session::Session,
    settings::Settings,
    shell::Order,
    who::Facts,
    words,
};

pub const APP: AppInfo = AppInfo {
    id: "terminal",
    name: "Terminal",
};
pub const MAIN: &str = "main";
pub const SCREEN: &str = "terminal.screen";
pub const TABS: &str = "terminal.tabs";
pub const FIND: &str = "terminal.find";

/// How long a cursor that blinks is there, and then not.
const BLINK: Duration = Duration::from_millis(530);
/// After as many it stops, which is ten seconds after something has happened last. Each one wakes up the computer.
const MOST_BLINKS: u32 = 19;
/// Between the news of a tab. A program can ring or change its title without an end, and each time is work for the taskbar,
/// too.
const REST: Duration = Duration::from_millis(100);
/// After something was written, the name of the tab is looked up once, and not for each line.
const SOON: Duration = Duration::from_millis(250);
/// While `sudo` waits for the password, somebody looks again after twice as long each time, which makes a minute in all.
const MOST_WAITED: u32 = 7;

pub enum Msg {
    Call(u64, Call),
    /// A picture pasted into this tab, which may no longer be in front.
    Picture(u64, Option<String>),
    /// The rest after the last news of a tab is over.
    Listen(u64),
    /// Time to look what runs in a tab.
    LookInside(u64),
    /// The same if nobody has looked since, and `sudo` still waited at the time.
    LookAgain(u64, u32),
    Blink,
    /// A word under the pointer is the name of a file, or not.
    IsFile {
        tab: u64,
        word: String,
        file: Option<PathBuf>,
    },
    Ask(Wish),
    /// Something couldn't be opened, or could.
    Trouble(Option<String>),
}

/// What the window asks before it does something.
pub enum Asking {
    /// These programs would end: the tab, or `None` for all of them.
    Close(Option<u64>, Vec<String>),
    /// Into this tab.
    Paste(u64, String),
}

pub struct Terminal {
    pub(crate) png_only: bool,
    pub(crate) runtime: Option<PathBuf>,
    pub(crate) tabs: Vec<Rc<Session>>,
    pub(crate) front: usize,
    next: u64,
    pub(crate) settings: Settings,
    /// The rest of the desktop.
    outside: Ask,
    facts: Rc<Facts>,
    pub(crate) palette: Rc<Palette>,
    pub(crate) asking: Option<Asking>,
    pub(crate) trouble: Option<String>,
    pub(crate) setting: bool,
    pub(crate) ctrl: bool,
    /// The window has the keyboard, and the screen in it.
    pub(crate) active: bool,
    pub(crate) lit: bool,
    blinks: bool,
    /// How often it has blinked since something was typed or written.
    quiet: u32,
    /// Tabs that wait for somebody to look what runs in them.
    pub(crate) looking: Vec<u64>,
    pub(crate) ours: Rc<[Shortcut]>,
    pub(crate) folder: Option<PathBuf>,
}

/// All that the menu bar has a key for. The program in front doesn't get these.
const KEYS: [&str; 14] = [
    "Ctrl+Shift+T",
    "Ctrl+Shift+N",
    "Ctrl+Shift+W",
    "Ctrl+Shift+Q",
    "Ctrl+Shift+C",
    "Ctrl+Shift+V",
    "Ctrl+Shift+A",
    "Ctrl+Shift+F",
    "Ctrl+Plus",
    "Ctrl+-",
    "Ctrl+0",
    "Ctrl+Tab",
    "Ctrl+Shift+Tab",
    "Alt+F4",
];

impl Terminal {
    /// A window with one tab.
    pub fn new(order: Order, ask: Ask, cx: &mut Cx<Msg>) -> Terminal {
        Terminal::knowing(Facts::here(), order, ask, cx)
    }

    /// The same with other facts about what runs.
    pub fn knowing(facts: Facts, order: Order, ask: Ask, cx: &mut Cx<Msg>) -> Terminal {
        let settings = cx.preferences_as::<Settings>().checked();
        let palette = Rc::new(Palette::new(settings.ground, Look::built_in()));
        let mut own = Terminal {
            png_only: false,
            runtime: std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from),
            tabs: Vec::new(),
            front: 0,
            next: 1,
            settings,
            outside: ask,
            facts: Rc::new(facts),
            palette,
            asking: None,
            trouble: None,
            setting: false,
            ctrl: false,
            active: false,
            lit: true,
            blinks: false,
            quiet: 0,
            looking: Vec::new(),
            ours: KEYS.iter().filter_map(|keys| keys.parse().ok()).collect(),
            folder: order.folder.clone(),
        };
        own.open(&order, cx);
        own
    }

    pub(crate) fn open(&mut self, order: &Order, cx: &mut Cx<Msg>) {
        let (number, sender) = (self.next, cx.sender());
        self.next += 1;
        let call = move |call| sender.send(Msg::Call(number, call));
        let palette = self.palette.clone();
        let facts = self.facts.clone();
        match Session::start(number, order, &self.settings, &palette, facts, call) {
            Ok(session) => {
                self.ask(Wish::Group(session.shell()), cx);
                let at = (self.front + 1).min(self.tabs.len());
                self.tabs.insert(at, Rc::new(session));
                self.go(at, cx);
                self.look_soon(number, cx);
            }
            Err(error) => {
                let what = order.command.first().map_or("The shell", String::as_str);
                self.trouble = Some(format!("{} can't start: {error}.", words::plain(what, 60)));
            }
        }
    }

    pub(crate) fn tab(&self) -> Option<&Rc<Session>> {
        self.tabs.get(self.front)
    }

    /// Another tab comes to the front.
    pub(crate) fn go(&mut self, at: usize, cx: &mut Cx<Msg>) {
        if at >= self.tabs.len() {
            return;
        }
        if self.active
            && let Some(old) = self.tab().filter(|_| at != self.front)
        {
            old.focus(false);
        }
        self.front = at;
        let tab = &self.tabs[at];
        tab.rang.set(false);
        if self.active {
            tab.focus(true);
        }
        self.say_what_shows(cx);
        cx.focus(MAIN, SCREEN);
        self.wake_cursor(cx);
    }

    /// What is seen of a window goes before what is hidden, and what runs in here isn't Terminal. Also said to a desktop that has
    /// replaced the one before.
    fn say_what_shows(&self, cx: &mut Cx<Msg>) {
        cx.desktop(ToCompositor::Runs {
            window: MAIN.into(),
            pid: self.tab().map(|tab| tab.shell()),
        });
    }

    /// A tab is gone, and the one beside it comes to the front.
    pub(crate) fn drop_tab(&mut self, number: u64, cx: &mut Cx<Msg>) {
        let Some(at) = self.place(number) else { return };
        self.tabs.remove(at);
        if let Some(Asking::Close(Some(asked), _) | Asking::Paste(asked, _)) = &self.asking
            && *asked == number
        {
            self.asking = None;
        }
        let was_front = at == self.front;
        if self.front > at || self.front == self.tabs.len() {
            self.front = self.front.saturating_sub(1);
        }
        if self.tabs.is_empty() {
            self.asking = None;
        } else if was_front {
            self.go(self.front, cx);
        }
    }

    pub(crate) fn place(&self, number: u64) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.number == number)
    }

    /// Closes a tab, or asks first if something runs in there.
    pub(crate) fn close(&mut self, at: usize, cx: &mut Cx<Msg>) {
        let Some(tab) = self.tabs.get(at) else { return };
        let number = tab.number;
        match tab.busy_with() {
            Some(program) => self.asking = Some(Asking::Close(Some(number), vec![program])),
            None => self.drop_tab(number, cx),
        }
    }

    pub(crate) fn close_all(&mut self) {
        let busy: Vec<String> = self.tabs.iter().filter_map(|tab| tab.busy_with()).collect();
        if busy.is_empty() {
            self.tabs.clear();
        } else {
            self.asking = Some(Asking::Close(None, busy));
        }
    }

    pub(crate) fn paste(&mut self, text: String, cx: &mut Cx<Msg>) {
        let Some(tab) = self.tab() else { return };
        if tab.needs_question(&text) {
            // Both signs are the key Return for whoever gets them.
            let text = text.replace("\r\n", "\n").replace('\r', "\n");
            self.asking = Some(Asking::Paste(tab.number, text));
            return;
        }
        tab.paste(&text);
        self.typed(cx);
    }

    pub(crate) fn typed(&mut self, cx: &mut Cx<Msg>) {
        if let Some(tab) = self.tab() {
            tab.go_to_end();
            tab.unmark();
        }
        self.wake_cursor(cx);
    }

    // --- The cursor -------------------------------------------------------------------------------------------------

    /// It is there at once when something happens, and blinks from then on for a while.
    pub(crate) fn wake_cursor(&mut self, cx: &mut Cx<Msg>) {
        self.quiet = 0;
        self.lit = true;
        if !self.blinks && self.active && self.settings.blinks {
            self.blinks = true;
            cx.after(BLINK, Msg::Blink);
        }
    }

    pub(crate) fn blink(&mut self, cx: &mut Cx<Msg>) {
        self.quiet += 1;
        if !self.active || !self.settings.blinks || self.quiet > MOST_BLINKS {
            (self.blinks, self.lit) = (false, true);
            return;
        }
        // While somebody types, it stays.
        self.lit = self.quiet % 2 == 1;
        cx.after(BLINK, Msg::Blink);
    }

    // --- Settings ---------------------------------------------------------------------------------------------------

    pub(crate) fn set(&mut self, settings: Settings) {
        if settings == self.settings {
            return;
        }
        self.settings = settings;
        let palette = Rc::new(Palette::new(self.settings.ground, Look::built_in()));
        self.palette = palette.clone();
        self.tabs
            .iter()
            .for_each(|tab| tab.set(&self.settings, &palette));
    }

    // --- What programs do -------------------------------------------------------------------------------------------

    fn look_soon(&mut self, number: u64, cx: &mut Cx<Msg>) {
        if !self.looking.contains(&number) {
            self.looking.push(number);
            cx.after(SOON, Msg::LookInside(number));
        }
    }

    /// Finds out what runs in a tab. `waited` says how often that was done for a `sudo` that waits.
    pub(crate) fn look_inside(&mut self, number: u64, waited: u32, cx: &mut Cx<Msg>) {
        let Some(at) = self.place(number) else { return };
        let tab = &self.tabs[at];
        if at == self.front {
            tab.look_inside();
        } else {
            tab.look_from_behind();
        }
        // With the right password, a program can start without a word.
        let waited = if tab.asks() && waited < MOST_WAITED {
            waited + 1
        } else {
            0
        };
        tab.waited.set(waited);
        if waited > 0 {
            cx.after(SOON * (1 << waited), Msg::LookAgain(number, waited));
        }
    }

    pub(crate) fn look_again(&mut self, number: u64, waited: u32, cx: &mut Cx<Msg>) {
        let tab = self.place(number).map(|at| &self.tabs[at]);
        if tab.is_some_and(|tab| tab.waited.get() == waited) {
            self.look_inside(number, waited, cx);
        }
    }

    pub(crate) fn called(&mut self, number: u64, call: Call, cx: &mut Cx<Msg>) {
        let Some(at) = self.place(number) else { return };
        if call == Call::Output {
            self.look_soon(number, cx);
            if at == self.front {
                self.wake_cursor(cx);
            }
            return;
        }
        if call == Call::Gone {
            self.tabs[at].is_gone();
            self.look_soon(number, cx);
            return;
        }
        cx.after(REST, Msg::Listen(number));
        let tab = self.tabs[at].clone();
        let news = tab.news();
        if news.bell {
            let seen = at == self.front && self.active;
            // Once is enough until somebody looks.
            if !tab.rang.replace(!seen) && !seen {
                cx.ring(MAIN);
            }
        }
        if let Some(text) = news.copied {
            cx.copy(text);
        }
        if let Some(text) = news.marked {
            cx.offer_marked(text);
        }
        if let Some(code) = news.ended
            && !tab.stays(code)
        {
            self.drop_tab(number, cx);
        }
    }

    /// Asks the desktop for something, and says so if it doesn't happen.
    pub(crate) fn ask(&self, wish: Wish, cx: &mut Cx<Msg>) {
        let answer = (self.outside)(wish);
        cx.spawn(async { Msg::Trouble(answer.await.err()) });
    }

    // --- Links ------------------------------------------------------------------------------------------------------

    /// Whether a word is a file is a question for the disk, which can take a while.
    fn look_for_file(&mut self, cx: &mut Cx<Msg>) {
        let Some(tab) = self.tab() else { return };
        let link = tab.link.borrow();
        let Some(Target::Perhaps(word)) = link.as_ref().map(|link| &link.target) else {
            return;
        };
        let (number, word, folder) = (tab.number, word.clone(), tab.folder());
        cx.work(move || {
            let file = links::file(&word, folder.as_deref());
            Msg::IsFile {
                tab: number,
                word,
                file,
            }
        });
    }

    pub(crate) fn found_file(&mut self, number: u64, word: &str, file: Option<PathBuf>) {
        let Some(tab) = self.place(number).map(|at| &self.tabs[at]) else {
            return;
        };
        let mut link = tab.link.borrow_mut();
        let is_it = link
            .as_ref()
            .is_some_and(|link| link.target == Target::Perhaps(word.into()));
        if is_it {
            *link = file.and_then(|file| {
                Some(links::Link {
                    target: Target::File(file),
                    ..link.take()?
                })
            });
        }
    }

    pub(crate) fn follow_link(&mut self, cx: &mut Cx<Msg>) {
        let link = self.tab().and_then(|tab| tab.link.borrow().clone());
        let target = match link.map(|link| link.target) {
            Some(Target::Address(address)) => address,
            Some(Target::File(file)) => file.to_string_lossy().into_owned(),
            _ => return,
        };
        cx.activation_token(move |token| Msg::Ask(Wish::Open { target, token }));
    }

    pub(crate) fn event_of_screen(&mut self, did: Did, cx: &mut Cx<Msg>) {
        match did {
            Did::Typed => self.wake_cursor(cx),
            // The next picture shows it.
            Did::Marked => {}
            Did::MarkedAll => {
                if let Some(text) = self.tab().and_then(|tab| tab.marked()) {
                    cx.offer_marked(text);
                }
            }
            Did::Link(ctrl) => {
                self.ctrl = ctrl;
                if ctrl {
                    self.look_for_file(cx);
                }
            }
            Did::Open => self.follow_link(cx),
            Did::Close => {
                if let Some(number) = self.tab().map(|tab| tab.number) {
                    self.drop_tab(number, cx);
                }
            }
            Did::Zoom(by) => self.set(self.settings.zoomed(by)),
            Did::Focus(has) => {
                self.active = has;
                self.ctrl = false;
                if has {
                    self.say_what_shows(cx);
                }
                if let Some(tab) = self.tab().filter(|_| has) {
                    tab.rang.set(false);
                    // Perhaps a window about `sudo` was in front, and has its answer.
                    self.look_soon(tab.number, cx);
                }
                self.wake_cursor(cx);
            }
        }
    }
}
