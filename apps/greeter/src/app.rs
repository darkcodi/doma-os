//! The greeter as an app: carries out what [`Greeter`] decides, and shows it.

use crate::greetd::Greetd;
use crate::greeter::{Do, Greeter, Leave, session};
use crate::power;
use doma_desktop::{ToCompositor, ToProgram, Topic};
use doma_lock::app::{Painted, Walls, paint, pixels};
use doma_lock::card::{Attempt, PATIENCE};
use doma_lock::clock::{Clock, until_next_minute};
use doma_lock::cover::{Cover, Window, Words, layout_button, who};
use doma_lock::field::{edit, open_field};
use doma_lock::known::{self, Known};
use doma_lock::layouts::Layouts;
use doma_lock::person::{Person, System, computer};
use doma_lock::sleep::{self, Sleep};
use doma_lock::talk::Say;
use doma_lock::wallpaper::Wallpaper;
use doma_toolkit::{
    App, AppInfo, Bar, BarKeyboard, Cx, Event, Extent, Layer, MenuItem, Sender, Type, View, ViewCx,
    What, WindowSpec, button, label, row,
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
    icon: "home",
    submit: "Sign in",
    submit_id: "sign-in",
};

/// The key of the window on the only display.
const MAIN: &str = "greeter";

/// Exists once the greeter shows. The boot isn't counted as a good one before.
const READY: &str = "/run/doma-greeter/ready";

/// What the greeter finds when it starts.
pub struct Start {
    pub people: Vec<Person>,
    pub computer: Option<String>,
    /// `Doma 1.0`
    pub version: String,
    pub layouts: Layouts,
    pub wallpaper: Wallpaper,
    pub service: Greetd,
    /// Whether to listen to logind for sleep.
    pub hears_sleep: bool,
    /// The file to make once the greeter shows.
    pub ready: Option<PathBuf>,
}

impl Start {
    pub fn here() -> Start {
        let folder = known::folder();
        let known = Known::read(&folder);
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
            version: match &system.build {
                Some(build) => format!("Doma {build}"),
                None => "Doma".into(),
            },
            layouts: Layouts::new(known.keyboard.as_deref().unwrap_or_default()),
            wallpaper: known.picture(&folder),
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
    /// The clock is about to be wrong.
    Minute(u32),
    Painted(Painted),
    Sleep(Sleep),
}

pub struct GreeterScreen {
    greeter: Greeter,
    service: Arc<Greetd>,
    clock: Clock,
    /// Only the newest timer for the clock counts.
    minute: u32,
    wallpaper: Wallpaper,
    walls: RefCell<Walls>,
    sender: Sender<Msg>,
    /// The keyboard layout in use, as the last view saw it.
    layout: Cell<u32>,
    /// The displays that are on, the one to sign in at first.
    displays: Vec<String>,
    ready: Option<PathBuf>,
}

impl GreeterScreen {
    pub fn start(start: Start, cx: &mut Cx<Msg>) -> GreeterScreen {
        let mut screen = GreeterScreen {
            greeter: Greeter::new(start.people, start.computer, start.version, start.layouts),
            service: Arc::new(start.service),
            clock: Clock::at(cx.now()),
            minute: 0,
            wallpaper: start.wallpaper,
            walls: RefCell::default(),
            sender: cx.sender(),
            layout: Cell::new(0),
            displays: Vec::new(),
            ready: start.ready,
        };
        screen.look_at_the_clock(cx);
        cx.desktop(ToCompositor::Watch {
            what: vec![Topic::Displays],
        });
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
    fn who(&self) -> Vec<View> {
        let computer = self.greeter.computer.as_deref();
        let Some(person) = self.greeter.person() else {
            let typed = self.greeter.account();
            let account = open_field("greeter.account", "Name", typed)
                .disabled(self.greeter.is_busy())
                .margins(0, 0, 8, 0)
                // Once there is a name, a wrong password leads back to the password.
                .when(typed.is_empty(), |field| field.first_focus());
            return vec![account];
        };
        if self.greeter.people().len() == 1 {
            return vec![who("greeter.who".into(), &person.name, computer)];
        }
        let choice = button("greeter.who", person.name.as_str())
            .compact()
            .text(Type::Lead)
            .tooltip("Somebody else")
            .disabled(self.greeter.is_busy())
            .with_menu();
        let on = computer.map(|computer| label("", format!("on {computer}")).soft());
        vec![
            row([choice].into_iter().chain(on))
                .gap(6)
                .margins(0, 0, 8, 0),
        ]
    }
}

impl App for GreeterScreen {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        let bar = |key: String, display: Option<String>, keyboard| {
            let bar = Bar {
                name: INFO.id.into(),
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
        let greeter = &self.greeter;
        let size = pixels(cx);
        let wallpaper = self.walls.borrow_mut().get(size, || {
            let sender = self.sender.clone();
            paint(&self.wallpaper, size, move |painted| {
                sender.send(Msg::Painted(painted));
            });
        });
        let card = Window {
            words: WORDS,
            who: self.who(),
            card: &greeter.card,
            note: greeter.note(),
            busy: greeter.is_busy(),
            caps_lock: cx.caps_lock(),
        };
        let leave = |id: &str, words: &str| button(id, words).disabled(!greeter.can_leave());
        self.layout.set(cx.keyboard_layout());
        let layout = layout_button(WORDS, &greeter.layouts.using(self.layout.get()));
        Cover {
            words: WORDS,
            wallpaper,
            clock: self.clock.clone(),
            window: is_main.then(|| card.view(cx)),
            remark: greeter.version.clone(),
            corner: layout
                .into_iter()
                .chain([
                    leave("greeter.restart", "Restart"),
                    leave("greeter.shut-down", "Shut down"),
                ])
                .filter(|_| is_main)
                .collect(),
        }
        .view(cx)
    }

    fn menu(&self, _: &str, id: &str) -> Vec<MenuItem> {
        if id != "greeter.who" {
            return vec![];
        }
        let people = self.greeter.people().iter().enumerate();
        people
            .map(|(index, person)| {
                MenuItem::new(format!("greeter.person.{index}"), person.name.as_str())
                    .checked(self.greeter.person() == Some(person))
            })
            .collect()
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let next = match (event.id.as_str(), event.what) {
            (_, What::Cancel) => self.greeter.cancel(),
            ("greeter.sign-in", What::Activate) => self.greeter.submit(),
            ("greeter.restart", What::Activate) => self.greeter.leave(Leave::Restart),
            ("greeter.shut-down", What::Activate) => self.greeter.leave(Leave::ShutDown),
            ("greeter.keyboard", What::Activate) => {
                let layout = self.greeter.layouts.using(self.layout.get()).next();
                cx.desktop(ToCompositor::SetLayout { layout });
                cx.focus(event.window, "greeter.password");
                vec![]
            }
            ("greeter.who", What::Activate) => {
                cx.open_menu(event.window, event.id);
                vec![]
            }
            (id, What::Activate) => match id.strip_prefix("greeter.person.").map(str::parse) {
                Some(Ok(index)) => {
                    cx.focus(event.window, "greeter.password");
                    self.greeter.choose(index)
                }
                _ => vec![],
            },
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
            Msg::Minute(minute) => {
                if minute == self.minute {
                    self.look_at_the_clock(cx);
                }
                vec![]
            }
            Msg::Painted(painted) => {
                self.walls.get_mut().put(painted);
                // The first picture is on its way to the display by now, so somebody can sign in.
                if let Some(path) = self.ready.take() {
                    tell_boot(path, cx);
                }
                vec![]
            }
            Msg::Sleep(Sleep::Coming) => self.greeter.falls_asleep(),
            Msg::Sleep(Sleep::Over) => {
                self.look_at_the_clock(cx);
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
