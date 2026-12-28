//! The lock screen as an app: carries out what [`Lock`] decides, and shows it.

use crate::behind::{self, Behind, Made, Order, Tries, What as Picture};
use crate::card::{Attempt, PATIENCE};
use crate::checker::{Check, Program};
use crate::clock::{self, Clock, until_next_minute};
use crate::cover::{Dialog, Words, cover_with, ground, version};
use crate::field::{edit, fixed_field};
use crate::known::{self, Known};
use crate::layouts::Layouts;
use crate::lock::{Do, Lock};
use crate::person::{Person, System, computer, state_folder};
use crate::photos::Photos;
use crate::power::{self, About, Leave};
use crate::scene;
use crate::sleep;
use crate::talk::Say;
use doma_desktop::{LockState, ToCompositor, ToProgram, Topic};
use doma_profile::{Scene, ScreenSaver, Setup};
use doma_toolkit::{App, AppInfo, Cx, Event, Key, Kind, View, ViewCx, What, WindowSpec};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;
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
    /// What shows while nobody is there. `None` asks the profile.
    pub saver: Option<ScreenSaver>,
    pub home: PathBuf,
    /// Where to remember that a picture has ended this program.
    pub tries: Tries,
}

impl Start {
    pub fn here() -> Start {
        let known = Known::read(&known::folder());
        let system = System::here();
        let me = Person::me();
        let name = known.name_of(&me.account).unwrap_or(&me.name).to_owned();
        let picture = known.picture_of(&me.account);
        Start {
            person: Person { name, ..me }.with_picture(picture),
            computer: computer(state_folder().as_deref(), &system),
            version: version(system.release()),
            checker: Program::here(),
            hears_system: true,
            saver: None,
            home: std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_default(),
            tries: Tries::new(std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)),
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
    /// What the owner has chosen to see while nobody is there.
    Saver(ScreenSaver),
    Found(Arc<Photos>),
    Painted(Made),
    /// It is time for another photo.
    NextPhoto(u32),
}

/// The profile service may just be starting. Until it has answered, there is only the time on plain blue.
const PROFILE_PATIENCE: Duration = Duration::from_secs(3);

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
    /// Nobody is there: the picture lies over everything, and the displays may be off. `None` until the compositor has said so.
    picture: Option<bool>,
    displays_off: bool,
    /// There is no picture that could come back, and nobody has used the dialog for as long as that takes.
    unused: bool,
    home: PathBuf,
    /// `None` until the profile is read.
    saver: Option<ScreenSaver>,
    behind: Behind,
    /// Those that the owner has chosen, once they are found.
    photos: Option<Arc<Photos>>,
    /// Counts on with every photo.
    photo: usize,
    /// For how many minutes it has been there.
    photo_minutes: u32,
    /// Only the newest timer for the next photo counts.
    photo_timer: u32,
    /// How many letters the password has that is being checked. The lights in the windows stay on until it is wrong.
    checked: usize,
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
            picture: None,
            displays_off: false,
            unused: false,
            home: start.home,
            saver: None,
            behind: Behind::new(cx.sender(), start.tries),
            photos: None,
            photo: 0,
            photo_minutes: 0,
            photo_timer: 0,
            checked: 0,
        };
        screen.look_at_the_clock(cx);
        cx.desktop(ToCompositor::Watch {
            what: vec![Topic::Lock, Topic::Away],
        });
        if start.hears_system {
            cx.listen(|tell| sleep::listen(move |sleep| tell.send(Msg::Sleep(sleep))));
            cx.listen(|tell| clock::listen(move || tell.send(Msg::Zone)));
        }
        match start.saver {
            Some(saver) => screen.shows(saver, cx),
            None => cx.spawn(async { Msg::Saver(chosen().await) }),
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

    /// The owner wants to see this while nobody is there.
    fn shows(&mut self, saver: ScreenSaver, cx: &mut Cx<Msg>) {
        if saver.shows == Scene::Photos {
            let (saver, home) = (saver.clone(), self.home.clone());
            let luck = cx.now().timestamp().as_nanosecond() as u64;
            cx.work(move || Msg::Found(Arc::new(Photos::find(&saver, &home, luck))));
        }
        self.saver = Some(saver);
        self.leave_no_picture(cx);
    }

    fn scene(&self) -> Scene {
        // Before anybody knows, it is plain blue with the time. That is no secret and needs nothing.
        self.saver.as_ref().map_or(Scene::Blue, |saver| saver.shows)
    }

    /// Without a picture there is nothing to put in front of the dialog. The compositor has to know, because the space bar only
    /// takes a picture away, and otherwise it is the first letter of a password.
    fn leave_no_picture(&self, cx: &mut Cx<Msg>) {
        if self.is_locked() && self.picture == Some(true) && self.scene() == Scene::None {
            cx.desktop(ToCompositor::LockPicture { shows: false });
        }
    }

    fn is_locked(&self) -> bool {
        !matches!(self.state, None | Some(LockState::Picture))
    }

    /// Whether the picture lies over the dialog. That is there all the same and takes letters: whoever types the password at once,
    /// without looking, has typed it.
    fn covers(&self) -> bool {
        match self.state {
            Some(LockState::Picture) => true,
            _ => self.picture == Some(true) && self.scene() != Scene::None,
        }
    }

    /// Letters that light windows.
    fn letters(&self) -> usize {
        let typed = self.lock.card.typed().letters();
        match self.lock.card.is_busy() {
            true => typed.max(self.checked),
            false => typed,
        }
    }

    /// What this display shows around the dialog, or in front of it. The time goes away where the dialog has it.
    fn picture(&self, window: &str, covers: bool, has_dialog: bool, cx: &ViewCx) -> View {
        let shows = self.scene();
        let what = match shows {
            Scene::DomaStreet | Scene::Village | Scene::Lighthouse => Some(Picture::Drawn {
                shows,
                clock: self.clock.clone(),
                letters: (!covers).then(|| behind::letters(self.letters())),
            }),
            Scene::Photos => {
                let photos = self.photos.as_ref().filter(|photos| !photos.is_empty());
                photos.map(|photos| Picture::Photo {
                    photos: photos.clone(),
                    number: self.photo,
                })
            }
            Scene::None | Scene::Blue => None,
        };
        let (width, height) = cx.window_size();
        let (width, height) = (cx.px(width).max(1) as u32, cx.px(height).max(1) as u32);
        let order = what.map(|what| Order {
            width,
            height,
            what,
        });
        let shown = order
            .filter(|_| !cx.is_trial())
            .and_then(|order| self.behind.get(window, &order));
        let has_time = !has_dialog && (covers || shows != Scene::None);
        let id = if covers { "picture" } else { "behind" };
        let clock = has_time.then_some(&self.clock);
        scene::cover(WORDS.id(id), shows, shown, clock)
    }

    /// Whether it is time for another photo, now that another minute has begun.
    fn count_photo_minute(&mut self) {
        let next = self.saver.as_ref().map_or(60, |saver| saver.next_photo);
        self.photo_minutes += 1;
        if next.is_multiple_of(60) && self.photo_minutes >= next / 60 {
            self.next_photo();
        }
    }

    fn next_photo(&mut self) {
        // One alone just stays.
        if self.photos.as_ref().is_some_and(|photos| photos.len() > 1) {
            self.photo += 1;
        }
        self.photo_minutes = 0;
    }

    /// Photos that don't change together with the clock have a timer, while somebody could see them.
    fn wait_for_photo(&mut self, cx: &mut Cx<Msg>) {
        self.photo_timer = self.photo_timer.wrapping_add(1);
        let several = self.photos.as_ref().is_some_and(|photos| photos.len() > 1);
        let next = self.saver.as_ref().map_or(60, |saver| saver.next_photo);
        if several && !self.displays_off && !next.is_multiple_of(60) {
            let time = Duration::from_secs(next.into());
            cx.after(time, Msg::NextPhoto(self.photo_timer));
        }
    }

    /// Nobody is there any more. Whoever comes next begins with an empty field, and types into it, whatever had the keyboard before:
    /// behind the picture nobody sees that.
    fn forget(&mut self, cx: &mut Cx<Msg>) {
        self.asking = None;
        if let Some(window) = &self.active {
            cx.focus(window.clone(), "lock.password");
        }
        if !self.lock.card.is_busy() {
            let next = self.lock.cancel();
            self.follow(next, cx);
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
        // Showing the dialog for a moment, and then the picture, would look like a mistake.
        let is_unknown = self.state.is_none() || self.is_locked() && self.picture.is_none();
        let covers = self.covers();
        let picture = match is_unknown {
            true => ground(),
            false => self.picture(window, covers, has_keyboard && !covers, cx),
        };
        let (behind, over) = match is_unknown || covers {
            true => (None, Some(picture)),
            false => (Some(picture), None),
        };
        if let Some(about) = self.asking.filter(|_| has_keyboard) {
            let question = power::question(WORDS, about, cx);
            let all = behind.into_iter().chain([question]).chain(over);
            return cover_with(WORDS, all);
        }
        let card = &self.lock.card;
        let layouts = Layouts::of(cx);
        self.layouts.replace(layouts.clone());
        let dialog = has_keyboard.then(|| Dialog {
            words: WORDS,
            version: &self.version,
            clock: Some(&self.clock),
            picture: self.lock.person.picture.as_ref(),
            who: fixed_field(WORDS.id("who"), "Name", &self.lock.person.name),
            computer: self.lock.computer.as_deref(),
            card,
            note: card.note(),
            open: !card.is_granted(),
            layouts: &layouts,
            more: vec![],
        });
        let dialog = dialog.into_iter().flat_map(|dialog| dialog.view(cx));
        cover_with(WORDS, behind.into_iter().chain(dialog).chain(over))
    }

    fn desktop(&mut self, line: &ToProgram, cx: &mut Cx<Msg>) {
        match line {
            ToProgram::Lock { state } => self.state = Some(*state),
            ToProgram::Away {
                picture,
                displays_off,
                unused,
            } => {
                let before = self.picture.replace(*picture);
                let was_unused = std::mem::replace(&mut self.unused, *unused);
                let comes_back = *picture && before == Some(false);
                if (comes_back || *unused && !was_unused) && self.is_locked() {
                    self.forget(cx);
                }
                self.leave_no_picture(cx);
                if std::mem::replace(&mut self.displays_off, *displays_off) && !displays_off {
                    self.look_at_the_clock(cx);
                    self.wait_for_photo(cx);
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
                cx.focus(event.window, "lock.password");
                // Whoever does that is leaving. The picture comes when the compositor says so, which then knows that the next
                // key takes it away.
                if self.scene() != Scene::None {
                    cx.desktop(ToCompositor::LockPicture { shows: true });
                }
            }
            ("lock.unlock", What::Activate) => {
                cx.focus(event.window, "lock.password");
                self.checked = self.lock.card.typed().letters();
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
                self.count_photo_minute();
            }
            Msg::Minute(_) => {}
            Msg::Saver(saver) => self.shows(saver, cx),
            Msg::Found(photos) => {
                self.photos = Some(photos);
                self.wait_for_photo(cx);
            }
            Msg::Painted(made) => {
                self.photo = made.photo.unwrap_or(self.photo);
                self.behind.painted(made);
            }
            Msg::NextPhoto(timer) if timer == self.photo_timer && !self.displays_off => {
                self.next_photo();
                self.wait_for_photo(cx);
            }
            Msg::NextPhoto(_) => {}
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

/// What the profile says. **Without an answer it is the street,** as on a new computer: the lock never depends on this.
async fn chosen() -> ScreenSaver {
    let asked = async {
        let bus = zbus::Connection::session()
            .await
            .map_err(|e| e.to_string())?;
        let profile = doma_bus::ProfileProxy::new(&bus).await;
        let setup = profile.map_err(|e| e.to_string())?.setup().await;
        let setup = setup.map_err(|e| e.to_string())?;
        serde_json::from_str::<Setup>(&setup).map_err(|e| e.to_string())
    };
    let answer = tokio::time::timeout(PROFILE_PATIENCE, asked).await;
    match answer.unwrap_or_else(|_| Err("no answer".into())) {
        Ok(setup) => setup.screen_saver,
        Err(why) => {
            tracing::warn!("Nobody knows what the lock screen should show: {why}");
            ScreenSaver::default()
        }
    }
}
