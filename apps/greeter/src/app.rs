//! The greeter as an app: carries out what [`Greeter`] decides, and shows it.

use crate::greetd::Greetd;
use crate::greeter::{Do, Greeter, Leave, session};
use crate::light::{self, Step};
use crate::power;
use doma_desktop::{ToCompositor, ToProgram, Topic};
use doma_lock::card::{Attempt, PATIENCE};
use doma_lock::cover::{Dialog, Words, cover, cover_with, version};
use doma_lock::field::{edit, fixed_field, open_field};
use doma_lock::known::{self, Known};
use doma_lock::layouts::Layouts;
use doma_lock::person::{Person, System, computer};
use doma_lock::power::{self as power_button, About, BUTTON};
use doma_lock::sleep::{self, Sleep};
use doma_lock::talk::Say;
use doma_toolkit::{
    App, AppInfo, Bar, BarKeyboard, Cx, Event, Extent, Key, Layer, Sender, Value, View, ViewCx,
    What, WindowSpec, button, drop_down,
};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::Arc;

pub const INFO: AppInfo = AppInfo {
    id: "greeter",
    name: "Greeter",
};

const WORDS: Words = Words {
    app: "greeter",
    title: "Sign in",
    submit: "Sign in",
    submit_id: "sign-in",
    failed: "That didn't work",
};

/// The key of the window on the only display.
const MAIN: &str = "greeter";

/// Exists once the greeter shows. The boot isn't counted as a good one before.
const READY: &str = "/run/doma-greeter/ready";

/// What the greeter finds when it starts.
pub struct Start {
    pub people: Vec<Person>,
    pub computer: Option<String>,
    /// `Version 1.0`
    pub version: String,
    pub service: Greetd,
    /// Whether to listen to logind for sleep.
    pub hears_sleep: bool,
    /// The file to make once the greeter shows.
    pub ready: Option<PathBuf>,
}

impl Start {
    pub fn here() -> Start {
        let known = Known::read(&known::folder());
        let system = System::here();
        let accounts = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
        // On a virtual screen nobody has an account of their own. There, the file alone says who does.
        let people = match std::env::var_os("DOMA_SCREEN") {
            Some(_) if !known.users.is_empty() => known.everybody(),
            _ => known.people(&system, &accounts),
        };
        Start {
            people,
            computer: computer(None, &system),
            version: version(system.release()),
            service: Greetd::here(),
            hears_sleep: true,
            ready: std::env::var_os("DOMA_SCREEN")
                .is_none()
                .then(|| READY.into()),
        }
    }
}

pub enum Msg {
    Heard(Attempt, Say),
    Started(Attempt, Result<(), String>),
    Stays(String),
    /// The wait with this number has lasted too long.
    TooLong(u64),
    /// The first picture has been made.
    Shows,
    Sleep(Sleep),
    /// The brightness is as the last key wanted it.
    Lit,
}

pub struct GreeterScreen {
    greeter: Greeter,
    service: Arc<Greetd>,
    sender: Sender<Msg>,
    /// The keyboard layouts, as the last view saw them.
    layouts: RefCell<Layouts>,
    /// The displays that are on, the one to sign in at first.
    displays: Vec<String>,
    ready: Option<PathBuf>,
    /// A picture has been made.
    shows: Cell<bool>,
    /// The power button was pressed. Its question stands in front of the two buttons for the same.
    asks: bool,
    /// A key is changing the brightness. One that is held is faster than that.
    lights: bool,
}

impl GreeterScreen {
    pub fn start(start: Start, cx: &mut Cx<Msg>) -> GreeterScreen {
        let screen = GreeterScreen {
            greeter: Greeter::new(start.people, start.computer, start.version),
            service: Arc::new(start.service),
            sender: cx.sender(),
            layouts: RefCell::default(),
            displays: Vec::new(),
            ready: start.ready,
            shows: Cell::new(false),
            asks: false,
            lights: false,
        };
        cx.desktop(ToCompositor::Watch {
            what: vec![Topic::Displays],
        });
        if start.hears_sleep {
            cx.listen(|tell| sleep::listen(move |sleep| tell.send(Msg::Sleep(sleep))));
        }
        screen
    }

    fn follow(&mut self, next: Vec<Do>, cx: &mut Cx<Msg>) {
        if next.is_empty() {
            return;
        }
        for next in next {
            let service = self.service.clone();
            match next {
                Do::Begin(attempt, account) => cx.work_with(move |tell| {
                    let say = |say| tell.send(Msg::Heard(attempt, say));
                    say(service.begin(&account, &say));
                }),
                Do::Answer(attempt, secret) => cx.work_with(move |tell| {
                    let say = |say| tell.send(Msg::Heard(attempt, say));
                    say(service.answer(&secret, &say));
                }),
                Do::Stop(_) => service.stop(),
                Do::Start(attempt) => cx.work(move || {
                    let (command, environment) = session();
                    Msg::Started(attempt, service.start(&command, &environment))
                }),
                Do::End => cx.quit(),
                Do::Leave(how) => cx.listen(move |tell| async move {
                    if let Err(why) = power::leave(how).await {
                        tell.send(Msg::Stays(why));
                    }
                }),
            }
        }
        if let Some(turn) = self.greeter.card.waits() {
            cx.after(PATIENCE, Msg::TooLong(turn));
        }
    }

    /// Who signs in: a name, a choice of names, or a field for one.
    fn who(&self) -> View {
        let Some(person) = self.greeter.person() else {
            let typed = self.greeter.account();
            return open_field("greeter.account", "Name", typed)
                .disabled(self.greeter.is_busy())
                // Once there is a name, a wrong password leads back to the password.
                .when(typed.is_empty(), |field| field.first_focus());
        };
        if self.greeter.people().len() == 1 {
            return fixed_field("greeter.who", "Name", &person.name);
        }
        let names = self
            .greeter
            .people()
            .iter()
            .map(|person| person.name.as_str());
        drop_down("greeter.who", Some(self.greeter.chosen()), names)
            .name("Name")
            .disabled(self.greeter.is_busy())
    }
}

impl App for GreeterScreen {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        let bar = |key: String, display: Option<String>, keyboard| {
            let bar = Bar {
                // `doma screen` finds the controls of a bar by its name, so with two of them each needs its own.
                name: key.clone(),
                layer: Layer::Overlay,
                sides: [true; 4],
                keyboard,
                display,
                ..Bar::default()
            };
            WindowSpec::bar(key, bar, Extent::Fixed(0.0, 0.0))
        };
        // Nearly always there is one display, and then nobody has to know its name.
        if self.displays.len() < 2 {
            return vec![bar(MAIN.into(), None, BarKeyboard::Exclusive)];
        }
        let displays = self.displays.iter().enumerate();
        displays
            .map(|(index, name)| {
                // The keyboard is where somebody can sign in.
                let keyboard = match index {
                    0 => BarKeyboard::Exclusive,
                    _ => BarKeyboard::None,
                };
                bar(format!("{MAIN}@{name}"), Some(name.clone()), keyboard)
            })
            .collect()
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        let is_main = match (window.split_once('@'), self.displays.first()) {
            (Some((_, display)), Some(first)) => display == first,
            _ => true,
        };
        if !self.shows.replace(true) {
            self.sender.send(Msg::Shows);
        }
        if self.asks && is_main {
            return cover_with(WORDS, [power_button::question(WORDS, About::Nothing, cx)]);
        }
        let greeter = &self.greeter;
        let leave = |id: &str, words: &str| button(id, words).disabled(!greeter.can_leave());
        let layouts = Layouts::of(cx);
        self.layouts.replace(layouts.clone());
        let dialog = is_main.then(|| Dialog {
            words: WORDS,
            version: &greeter.version,
            clock: None,
            picture: greeter.person().and_then(|person| person.picture.as_ref()),
            who: self.who(),
            computer: greeter.computer.as_deref(),
            card: &greeter.card,
            note: greeter.note(),
            open: greeter.can_type(),
            layouts: &layouts,
            more: vec![
                leave("greeter.restart", "Restart"),
                leave("greeter.shut-down", "Shut down"),
            ],
        });
        cover(WORDS, dialog, None, cx)
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let next = match (event.id.as_str(), event.what) {
            ("greeter.leave.cancel", What::Activate) => {
                self.asks = false;
                cx.focus(event.window, "greeter.password");
                vec![]
            }
            (_, What::Cancel) if self.asks => {
                self.asks = false;
                cx.focus(event.window, "greeter.password");
                vec![]
            }
            ("greeter.leave.restart", What::Activate) => {
                self.asks = false;
                self.greeter.leave(Leave::Restart)
            }
            ("greeter.leave.shut-down", What::Activate) => {
                self.asks = false;
                self.greeter.leave(Leave::ShutDown)
            }
            (_, What::Cancel) => self.greeter.cancel(),
            ("greeter.sign-in", What::Activate) => {
                cx.focus(event.window, "greeter.password");
                self.greeter.submit()
            }
            ("greeter.restart", What::Activate) => self.greeter.leave(Leave::Restart),
            ("greeter.shut-down", What::Activate) => self.greeter.leave(Leave::ShutDown),
            ("greeter.keyboard", What::Activate) => {
                let layout = self.layouts.borrow().next();
                cx.desktop(ToCompositor::SetLayout { layout });
                cx.focus(event.window, "greeter.password");
                vec![]
            }
            ("greeter.who", What::Change(Value::Choice(index))) => {
                cx.focus(event.window, "greeter.password");
                self.greeter.choose(index)
            }
            ("greeter.password", what) => {
                if let Some(edit) = edit(what) {
                    self.greeter.edit(edit);
                }
                vec![]
            }
            ("greeter.account", what) => {
                if let Some(edit) = edit(what) {
                    self.greeter.edit_account(edit);
                }
                vec![]
            }
            (_, What::Key(press)) if press.key == Key::Other(BUTTON) => {
                if !self.asks && self.greeter.can_leave() {
                    self.asks = true;
                    cx.focus(event.window, "greeter.leave.shut-down");
                }
                vec![]
            }
            (_, What::Key(press)) => {
                if let Some(step) = Step::of(&press).filter(|_| !self.lights) {
                    self.lights = true;
                    cx.listen(move |tell| async move {
                        light::go(step).await;
                        tell.send(Msg::Lit);
                    });
                }
                vec![]
            }
            _ => vec![],
        };
        self.follow(next, cx);
    }

    fn desktop(&mut self, line: &ToProgram, _: &mut Cx<Msg>) {
        if let ToProgram::Displays { list, .. } = line {
            let mut on: Vec<_> = list.iter().filter(|display| display.on).collect();
            // From the left, as they stand on the desk. The owner's layout isn't known before they have signed in.
            on.sort_by_key(|display| (display.x, display.y));
            self.displays = on.iter().map(|display| display.name.clone()).collect();
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        let next = match message {
            Msg::Heard(attempt, say) => self.greeter.hear(attempt, say),
            Msg::Started(attempt, result) => self.greeter.started(attempt, result),
            Msg::Stays(why) => {
                self.greeter.stays(&why);
                vec![]
            }
            Msg::TooLong(turn) => self.greeter.took_too_long(turn),
            Msg::Shows => {
                // The first picture is on its way to the display by now, so somebody can sign in.
                if let Some(path) = self.ready.take() {
                    tell_boot(path, cx);
                }
                vec![]
            }
            Msg::Sleep(Sleep::Coming) => self.greeter.falls_asleep(),
            Msg::Sleep(Sleep::Over) => vec![],
            Msg::Lit => {
                self.lights = false;
                vec![]
            }
        };
        self.follow(next, cx);
    }
}

/// Makes the file that the boot waits for.
fn tell_boot(path: PathBuf, cx: &mut Cx<Msg>) {
    cx.listen(|_| async move {
        if let Err(e) = std::fs::write(&path, "") {
            tracing::warn!(
                "{} can't be written, so this boot won't count as a good one: {e}",
                path.display()
            );
        }
    });
}
