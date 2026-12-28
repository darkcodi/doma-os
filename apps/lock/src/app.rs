//! The lock screen as an app: carries out what [`Lock`] decides, and shows it.

use crate::card::{Attempt, PATIENCE};
use crate::checker::{Check, Program};
use crate::clock::{self, Clock, until_next_minute};
use crate::cover::{Dialog, Words, cover, cover_with, ground, version};
use crate::field::{edit, fixed_field};
use crate::known::{self, Known};
use crate::layouts::Layouts;
use crate::lock::{Do, Lock};
use crate::person::{Person, System, computer, state_folder};
use crate::power::{self, About, Leave};
use crate::scene::scene;
use crate::sleep;
use crate::talk::Say;
use doma_desktop::{LockState, ToCompositor, ToProgram, Topic};
use doma_profile::Scene;
use doma_toolkit::{App, AppInfo, Cx, Event, Key, Kind, View, ViewCx, What, WindowSpec};
use std::cell::RefCell;
use std::time::Duration;

pub const INFO: AppInfo = AppInfo {
    id: "lock",
    name: "Lock screen",
};

const WORDS: Words = Words {
    app: "lock",
    title: "This computer is locked",
    submit: "Unlock",
    submit_id: "unlock",
    failed: "It stays locked",
};

/// What the lock screen finds when it starts.
pub struct Start {
    pub person: Person,
    pub computer: Option<String>,
    /// `Version 1.0`
    pub version: String,
    /// `doma-check-password`, or why there is none.
    pub checker: Result<Program, String>,
    /// Whether to listen for sleep and for another time zone.
    pub hears_system: bool,
}

impl Start {
    pub fn here() -> Start {
        let known = Known::read(&known::folder());
        let system = System::here();
        let me = Person::me();
        let name = known.name_of(&me.account).unwrap_or(&me.name).to_owned();
        Start {
            person: Person { name, ..me },
            computer: computer(state_folder().as_deref(), &system),
            version: version(system.release()),
            checker: Program::here(),
            hears_system: true,
        }
    }
}

pub enum Msg {
    Heard(Attempt, Say),
    /// The wait with this number has lasted too long.
    TooLong(u64),
    /// The clock is about to be wrong.
    Minute(u32),
    /// The computer has another time zone.
    Zone,
    Sleep(sleep::Sleep),
    /// The computer was asked to turn off or to restart, and doesn't.
    Stays(String),
}

/// A press of the power button that has woken the computer isn't a question. It can arrive this much later.
const WAKES: Duration = Duration::from_secs(2);

pub struct LockScreen {
    lock: Lock,
    clock: Clock,
    /// Only the newest timer for the clock counts.
    minute: u32,
    version: String,
    checker: Result<Program, String>,
    check: Option<Check>,
    /// As the last view saw them.
    layouts: RefCell<Layouts>,
    /// The window that has the keyboard, or had it last. There is one for each display.
    active: Option<String>,
    open: bool,
    /// What the power button has brought up.
    asking: Option<About>,
    /// When the computer woke up for the last time.
    woke: Option<jiff::ZonedDateTime>,
    /// What the compositor says about the session. `None` until it has said something.
    state: Option<LockState>,
    /// Nobody is there: the picture lies over everything, and the displays may be off.
    picture: bool,
    displays_off: bool,
}

impl LockScreen {
    pub fn start(start: Start, cx: &mut Cx<Msg>) -> LockScreen {
        let mut screen = LockScreen {
            lock: Lock::new(start.person, start.computer),
            clock: Clock::at(cx.now()),
            minute: 0,
            version: start.version,
            checker: start.checker,
            check: None,
            layouts: RefCell::default(),
            active: None,
            open: false,
            asking: None,
            woke: None,
            state: None,
            picture: false,
            displays_off: false,
        };
        screen.look_at_the_clock(cx);
        cx.desktop(ToCompositor::Watch {
            what: vec![Topic::Lock, Topic::Away],
        });
        if start.hears_system {
            cx.listen(|tell| sleep::listen(move |sleep| tell.send(Msg::Sleep(sleep))));
            cx.listen(|tell| clock::listen(move || tell.send(Msg::Zone)));
        }
        screen
    }

    fn look_at_the_clock(&mut self, cx: &mut Cx<Msg>) {
        self.clock = Clock::at(cx.now());
        self.minute = self.minute.wrapping_add(1);
        // A clock that nobody can see stands still.
        if !self.displays_off {
            cx.after(until_next_minute(cx.now()), Msg::Minute(self.minute));
        }
    }

    /// What lies over the dialog. It is there all the same and takes letters: whoever types the password at once, without
    /// looking, has typed it.
    fn over_the_dialog(&self) -> Option<View> {
        match self.state {
            // Showing the dialog for a moment, and then the picture, would look like a mistake.
            None => Some(ground()),
            Some(LockState::Picture) => Some(scene(WORDS, Scene::Blue, &self.clock)),
            Some(_) => self.picture.then(|| scene(WORDS, Scene::Blue, &self.clock)),
        }
    }

    fn follow(&mut self, next: Vec<Do>, cx: &mut Cx<Msg>) {
        if next.is_empty() {
            return;
        }
        for next in next {
            match next {
                Do::Begin(attempt) => self.begin(attempt, cx),
                Do::Answer(_, secret) => {
                    if let Some(check) = &mut self.check {
                        check.answer(&secret);
                    }
                }
                Do::Stop(_) => self.check = None,
                Do::Open => {
                    self.check = None;
                    self.open = true;
                }
            }
        }
        if let Some(turn) = self.lock.card.waits() {
            cx.after(PATIENCE, Msg::TooLong(turn));
        }
    }

    /// Back to the password.
    fn go_back(&mut self, window: String, cx: &mut Cx<Msg>) {
        self.asking = None;
        cx.focus(window, "lock.password");
    }

    fn begin(&mut self, attempt: Attempt, cx: &mut Cx<Msg>) {
        let tell = cx.sender();
        let begun = self.checker.clone().and_then(|program| {
            Check::begin(&program, move |say| tell.send(Msg::Heard(attempt, say)))
        });
        match begun {
            Ok(check) => self.check = Some(check),
            Err(why) => {
                // Said through the same door as everything else, and nothing else follows from it.
                self.lock.no_checker(attempt, &why);
            }
        }
    }
}

impl App for LockScreen {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        // Leaving this window out is what opens the session, and nothing else does. A crash, a signal or an update ends
        // the program without it, and the compositor keeps everything covered.
        if self.open {
            return vec![];
        }
        let mut window = WindowSpec::new("lock", WORDS.title, 0.0, 0.0);
        window.kind = Kind::Lock;
        vec![window]
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        // Until a display has got the keyboard, any of them could.
        let has_keyboard = self.active.as_deref().is_none_or(|active| active == window);
        let over = self.over_the_dialog();
        if let Some(about) = self.asking.filter(|_| has_keyboard) {
            let question = power::question(WORDS, about, cx);
            return cover_with(WORDS, std::iter::once(question).chain(over));
        }
        let card = &self.lock.card;
        let layouts = Layouts::of(cx);
        self.layouts.replace(layouts.clone());
        let dialog = has_keyboard.then(|| Dialog {
            words: WORDS,
            version: &self.version,
            clock: Some(&self.clock),
            who: fixed_field(WORDS.id("who"), "Name", &self.lock.person.name),
            computer: self.lock.computer.as_deref(),
            card,
            note: card.note(),
            open: !card.is_granted(),
            layouts: &layouts,
            more: vec![],
        });
        cover(WORDS, dialog, over, cx)
    }

    fn desktop(&mut self, line: &ToProgram, cx: &mut Cx<Msg>) {
        match line {
            ToProgram::Lock { state } => self.state = Some(*state),
            ToProgram::Away {
                picture,
                displays_off,
            } => {
                self.picture = *picture;
                if std::mem::replace(&mut self.displays_off, *displays_off) && !displays_off {
                    self.look_at_the_clock(cx);
                }
            }
            _ => {}
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        match (event.id.as_str(), event.what) {
            ("", What::Active(true)) => self.active = Some(event.window),
            (_, What::Key(press)) if press.key == Key::Other(power::BUTTON) => {
                let wakes = |woke: &jiff::ZonedDateTime| {
                    cx.now().duration_since(woke).unsigned_abs() < WAKES
                };
                if !self.woke.as_ref().is_some_and(wakes) && self.asking.is_none() {
                    self.asking = Some(About::Programs);
                    cx.focus(event.window, "lock.leave.cancel");
                }
            }
            ("lock.leave.cancel", What::Activate) => self.go_back(event.window, cx),
            (_, What::Cancel) if self.asking.is_some() => self.go_back(event.window, cx),
            (id, What::Activate) if id.starts_with("lock.leave.") => {
                if let Some(how) = id.strip_prefix("lock.leave.").and_then(Leave::named) {
                    cx.listen(move |tell| async move {
                        if let Err(why) = power::leave(how).await {
                            tell.send(Msg::Stays(why));
                        }
                    });
                }
            }
            (_, What::Cancel) => {
                let next = self.lock.cancel();
                self.follow(next, cx);
            }
            ("lock.unlock", What::Activate) => {
                cx.focus(event.window, "lock.password");
                let next = self.lock.submit();
                self.follow(next, cx);
            }
            ("lock.keyboard", What::Activate) => {
                let layout = self.layouts.borrow().next();
                cx.desktop(ToCompositor::SetLayout { layout });
                cx.focus(event.window, "lock.password");
            }
            ("lock.password", what) => {
                if let Some(edit) = edit(what) {
                    self.lock.edit(edit);
                }
            }
            _ => {}
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::Heard(attempt, say) => {
                let next = self.lock.hear(attempt, say);
                self.follow(next, cx);
            }
            Msg::TooLong(turn) => {
                let next = self.lock.took_too_long(turn);
                self.follow(next, cx);
            }
            Msg::Minute(minute) if minute == self.minute && !self.displays_off => {
                self.look_at_the_clock(cx);
            }
            Msg::Minute(_) => {}
            Msg::Zone => self.look_at_the_clock(cx),
            Msg::Sleep(sleep::Sleep::Coming) => {
                let next = self.lock.falls_asleep();
                self.follow(next, cx);
            }
            Msg::Stays(why) => {
                tracing::warn!("the computer stays on: {why}");
                self.asking = Some(About::Stays);
            }
            Msg::Sleep(sleep::Sleep::Over) => {
                self.woke = Some(cx.now().clone());
                self.lock.wakes_up();
                // Timers stand still during sleep, and the time doesn't.
                self.look_at_the_clock(cx);
            }
        }
    }
}
