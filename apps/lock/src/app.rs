//! The lock screen as an app: carries out what [`Lock`] decides, and shows it.

use crate::card::{Attempt, PATIENCE};
use crate::checker::{self, Check};
use crate::clock::{Clock, until_next_minute};
use crate::cover::{Cover, Window, Words, layout_button, who};
use crate::field::edit;
use crate::known::{self, Known};
use crate::layouts::Layouts;
use crate::lock::{Do, Lock};
use crate::person::{Person, System, computer, state_folder};
use crate::sleep;
use crate::talk::Say;
use crate::wallpaper::Wallpaper;
use doma_desktop::ToCompositor;
use doma_look::LookPlace;
use doma_toolkit::{
    App, AppInfo, Cx, Event, Kind, Picture, Sender, View, ViewCx, What, WindowSpec,
};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::Arc;

pub const INFO: AppInfo = AppInfo {
    id: "lock",
    name: "Lock screen",
};

const WORDS: Words = Words {
    app: "lock",
    title: "Locked",
    icon: "lock",
    submit: "Unlock",
    submit_id: "unlock",
};

/// What the lock screen finds when it starts.
pub struct Start {
    pub person: Person,
    pub computer: Option<String>,
    pub layouts: Layouts,
    pub wallpaper: Wallpaper,
    /// `doma-check-password`, or why there is none.
    pub checker: Result<PathBuf, String>,
    /// Whether to listen to logind for sleep.
    pub hears_sleep: bool,
}

impl Start {
    pub fn here() -> Start {
        let folder = known::folder();
        let known = Known::read(&folder);
        let me = Person::me();
        let name = known.name_of(&me.account).unwrap_or(&me.name).to_owned();
        Start {
            person: Person { name, ..me },
            computer: computer(state_folder().as_deref(), &System::here()),
            layouts: Layouts::new(known.keyboard.as_deref().unwrap_or_default()),
            wallpaper: known.picture(&folder),
            checker: checker::program(),
            hears_sleep: true,
        }
    }
}

pub enum Msg {
    Heard(Attempt, Say),
    /// The wait with this number has lasted too long.
    TooLong(u64),
    /// The clock is about to be wrong.
    Minute(u32),
    Painted(Painted),
    Sleep(sleep::Sleep),
}

/// More displays than a computer has.
const MOST_WALLS: usize = 8;

/// A wallpaper for a display of this many pixels.
pub type Painted = ((u32, u32), Option<Arc<Picture>>);

/// Wallpapers, drawn beside the interface when a display is first seen.
#[derive(Debug, Default)]
pub struct Walls {
    drawn: Vec<Painted>,
}

impl Walls {
    /// The one for this display. The first time, `paint` is asked to draw it.
    pub fn get(&mut self, size: (u32, u32), paint: impl FnOnce()) -> Option<Arc<Picture>> {
        if let Some((_, picture)) = self.drawn.iter().find(|(own, _)| *own == size) {
            return picture.clone();
        }
        // So that it is asked for once, and also so that a display that has gone doesn't keep its picture for ever.
        if self.drawn.len() >= MOST_WALLS {
            self.drawn.remove(0);
        }
        self.drawn.push((size, None));
        paint();
        None
    }

    pub fn put(&mut self, (size, picture): Painted) {
        self.drawn.retain(|(own, _)| *own != size);
        self.drawn.push((size, picture));
    }
}

/// Draws a wallpaper on a thread of its own and hands it to `tell`.
pub fn paint(
    wallpaper: &Wallpaper,
    (width, height): (u32, u32),
    tell: impl FnOnce(Painted) + Send + 'static,
) {
    let wallpaper = wallpaper.clone();
    let work = move || {
        let picture = wallpaper.draw(&LookPlace::find(), width, height);
        tell(((width, height), picture.map(Arc::new)));
    };
    if let Err(e) = std::thread::Builder::new()
        .name("wallpaper".into())
        .spawn(work)
    {
        tracing::warn!("The wallpaper can't be drawn: {e}");
    }
}

/// The size of a window in the pixels of its display.
pub fn pixels(cx: &ViewCx) -> (u32, u32) {
    let (width, height) = cx.window_size();
    (
        cx.px(width).unsigned_abs().max(1),
        cx.px(height).unsigned_abs().max(1),
    )
}

pub struct LockScreen {
    lock: Lock,
    clock: Clock,
    /// Only the newest timer for the clock counts.
    minute: u32,
    wallpaper: Wallpaper,
    walls: RefCell<Walls>,
    checker: Result<PathBuf, String>,
    check: Option<Check>,
    sender: Sender<Msg>,
    /// The keyboard layout in use, as the last view saw it.
    layout: Cell<u32>,
    /// The window that has the keyboard, or had it last. There is one for each display.
    active: Option<String>,
    open: bool,
}

impl LockScreen {
    pub fn start(start: Start, cx: &mut Cx<Msg>) -> LockScreen {
        let mut screen = LockScreen {
            lock: Lock::new(start.person, start.computer, start.layouts),
            clock: Clock::at(cx.now()),
            minute: 0,
            wallpaper: start.wallpaper,
            walls: RefCell::default(),
            checker: start.checker,
            check: None,
            sender: cx.sender(),
            layout: Cell::new(0),
            active: None,
            open: false,
        };
        screen.look_at_the_clock(cx);
        if start.hears_sleep {
            cx.listen(|tell| sleep::listen(move |sleep| tell.send(Msg::Sleep(sleep))));
        }
        screen
    }

    fn look_at_the_clock(&mut self, cx: &mut Cx<Msg>) {
        self.clock = Clock::at(cx.now());
        self.minute = self.minute.wrapping_add(1);
        cx.after(until_next_minute(cx.now()), Msg::Minute(self.minute));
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

    fn begin(&mut self, attempt: Attempt, cx: &mut Cx<Msg>) {
        let tell = cx.sender();
        let begun = self.checker.clone().and_then(|program| {
            Check::begin(&program, &[], move |say| {
                tell.send(Msg::Heard(attempt, say))
            })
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
        let card = &self.lock.card;
        self.layout.set(cx.keyboard_layout());
        let size = pixels(cx);
        let wallpaper = self.walls.borrow_mut().get(size, || {
            let sender = self.sender.clone();
            paint(&self.wallpaper, size, move |painted| {
                sender.send(Msg::Painted(painted));
            });
        });
        let person = &self.lock.person.name;
        let card = Window {
            words: WORDS,
            who: vec![who(WORDS.id("who"), person, self.lock.computer.as_deref())],
            card,
            note: card.note(),
            busy: card.is_busy(),
            caps_lock: cx.caps_lock(),
        };
        Cover {
            words: WORDS,
            wallpaper,
            clock: self.clock.clone(),
            window: has_keyboard.then(|| card.view(cx)),
            remark: "Your windows are still open".into(),
            corner: layout_button(WORDS, &self.lock.layouts.using(self.layout.get()))
                .into_iter()
                .filter(|_| has_keyboard)
                .collect(),
        }
        .view(cx)
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        match (event.id.as_str(), event.what) {
            ("", What::Active(true)) => self.active = Some(event.window),
            (_, What::Cancel) => {
                let next = self.lock.cancel();
                self.follow(next, cx);
            }
            ("lock.unlock", What::Activate) => {
                let next = self.lock.submit();
                self.follow(next, cx);
            }
            ("lock.keyboard", What::Activate) => {
                let layout = self.lock.layouts.using(self.layout.get()).next();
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
            Msg::Minute(minute) if minute == self.minute => self.look_at_the_clock(cx),
            Msg::Minute(_) => {}
            Msg::Painted(painted) => self.walls.get_mut().put(painted),
            Msg::Sleep(sleep::Sleep::Coming) => {
                let next = self.lock.falls_asleep();
                self.follow(next, cx);
            }
            Msg::Sleep(sleep::Sleep::Over) => {
                self.lock.wakes_up();
                // Timers stand still during sleep, and the time doesn't.
                self.look_at_the_clock(cx);
            }
        }
    }
}
