//! The welcome window as an app: carries out what [`Welcome`] decides, and shows it.

use crate::naming;
use crate::service::{Answer, OPEN_PROFILE, Service};
use crate::welcome::{Do, Page, Trouble, Welcome};
use doma_lock::person::{Person, System, state_folder};
use doma_toolkit::{
    Align, App, AppInfo, Control, Cx, DrawCx, Event, Extent, Kit, Look, Part, Point, Start, Type,
    Value, View, ViewCx, What, WindowSpec, button, buttons, column, icon, label, note, row,
    separator, side_pane, signs, spacer, text, text_field,
};
use std::sync::Arc;

pub const INFO: AppInfo = AppInfo {
    id: "welcome",
    name: "Welcome to Doma",
};

const WINDOW: &str = "welcome";
const TITLE: &str = "Getting started";
const NO_PROFILE: &str = "This computer has no profile yet. How do you want to begin?";

/// Doma's other programs, as far as this window needs them.
pub trait Desktop: Send + Sync + 'static {
    fn create(self: Arc<Self>, name: String, computer: String) -> Answer;
    fn open(self: Arc<Self>, app: &'static str, files: &'static [&'static str]) -> Answer;
    /// Answers once there is a profile, whoever made it.
    fn until_there_is_a_profile(self: Arc<Self>) -> Answer;
}

impl Desktop for Service {
    fn create(self: Arc<Self>, name: String, computer: String) -> Answer {
        Box::pin(async move { Service::create(&self, &name, &computer).await })
    }

    fn open(self: Arc<Self>, app: &'static str, files: &'static [&'static str]) -> Answer {
        Box::pin(async move { Service::open(&self, app, files).await })
    }

    fn until_there_is_a_profile(self: Arc<Self>) -> Answer {
        Box::pin(async move {
            let there = Service::until_there_is_a_profile(&self).await;
            there.map_err(|_| Trouble::Unavailable)
        })
    }
}

pub enum Msg {
    Created(Result<(), Trouble>),
    Opened(Result<(), Trouble>),
    ProfileIsThere,
    /// Explorer is on its way, and nothing is left to do.
    Done,
}

pub struct WelcomeWindow {
    welcome: Welcome,
    desktop: Arc<dyn Desktop>,
    /// The window is gone. The program stays until Explorer has been asked for.
    closed: bool,
}

/// Who sits here and at what, for [`WelcomeWindow::start`].
pub struct Here {
    pub person: Person,
    /// If somebody has chosen a name for this computer.
    pub computer: Option<String>,
    pub suggestion: String,
}

impl Here {
    pub fn find() -> Here {
        Here {
            person: Person::me(),
            computer: naming::chosen(state_folder().as_deref(), &System::here()),
            suggestion: naming::suggestion(),
        }
    }
}

impl WelcomeWindow {
    pub fn start(
        here: Here,
        desktop: Arc<dyn Desktop>,
        start: Start,
        cx: &mut Cx<Msg>,
    ) -> WelcomeWindow {
        let saved = start.saved_as();
        let there = desktop.clone().until_there_is_a_profile();
        cx.listen(|tell| async move {
            if there.await.is_ok() {
                tell.send(Msg::ProfileIsThere);
            }
        });
        WelcomeWindow {
            welcome: Welcome::new(here.person, here.computer, here.suggestion, saved),
            desktop,
            closed: false,
        }
    }

    fn follow(&mut self, next: Vec<Do>, cx: &mut Cx<Msg>) {
        let opens_files = next.contains(&Do::OpenFiles);
        for next in next {
            let desktop = self.desktop.clone();
            match next {
                Do::Create { name, computer } => {
                    let answer = desktop.create(name, computer);
                    cx.spawn(async { Msg::Created(answer.await) });
                }
                Do::OpenProfile => {
                    let answer = desktop.open(OPEN_PROFILE.0, OPEN_PROFILE.1);
                    cx.spawn(async { Msg::Opened(answer.await) });
                }
                Do::OpenFiles => {
                    let answer = desktop.open("explorer", &[]);
                    cx.spawn(async {
                        if let Err(why) = answer.await {
                            tracing::warn!("Explorer doesn't open: {why:?}");
                        }
                        Msg::Done
                    });
                }
                Do::Close => {
                    self.closed = true;
                    if !opens_files {
                        cx.quit();
                    }
                }
            }
        }
    }

    /// What there is to do, with a tick at what is done.
    fn steps(&self) -> View {
        let welcome = &self.welcome;
        // A computer that has its name already comes first, so that no tick stands below a step to do.
        let mut before = ["Your profile", "This computer"];
        if welcome.has_name() {
            before.reverse();
        }
        let now = match (welcome.is_creating(), welcome.page()) {
            (true, _) => 2,
            (false, Page::Name) => 1,
            (false, Page::Choose) => usize::from(welcome.has_name()),
        };
        let step = |at: usize, words: &str| {
            let done = at < now;
            let state = match (at == now, done) {
                (true, _) => "now",
                (false, true) => "done",
                (false, false) => "later",
            };
            let sign = View {
                control: Some(std::rc::Rc::new(Sign {
                    now: at == now,
                    done,
                })),
                ..View::new()
            };
            row([
                sign.size(16.0, 16.0).rigid(),
                text(words).when(at == now, View::strong),
            ])
            .id(format!("welcome.step.{}", at + 1))
            .role(Kit::ListItem)
            .name(words)
            .value(state)
            .margins(0.0, 0.0, 6.0, 0.0)
        };
        let steps = [
            step(0, before[0]),
            step(1, before[1]),
            step(2, "Your desktop"),
        ];
        side_pane("welcome.steps", "doma", "Doma", steps, [])
            .width(STEPS)
            .grow()
    }

    fn choices(&self) -> Vec<View> {
        let welcome = &self.welcome;
        let choice = |id: &str, picture: &str, title: &str, about: &str, words: &str| {
            row([
                icon(picture, 32.0),
                column([text(title).strong(), note(about)]).grow(),
                button(id, words)
                    .width(108.0)
                    .paddings(0.0, 4.0, 0.0, 4.0)
                    .disabled(welcome.is_busy()),
            ])
            .gap(12.0)
            .margins(14.0, 0.0, 0.0, 0.0)
        };
        vec![
            choice(
                "welcome.start-fresh",
                "display",
                "Start fresh",
                "A plain desktop. You add what you need.",
                "Start fresh",
            ),
            choice(
                "welcome.open-profile",
                "git",
                "Get your setup back",
                "Apps, settings and files from your private repository.",
                "Restore…",
            ),
            spacer(),
        ]
    }

    fn naming(&self) -> Vec<View> {
        let welcome = &self.welcome;
        let busy = welcome.is_busy();
        let field = text_field("welcome.computer", welcome.typed())
            .name("Name of this computer")
            .invalid(welcome.trouble().is_some())
            // Typing replaces the suggestion.
            .select(0..welcome.typed().len())
            .width(220.0)
            .disabled(busy)
            .first_focus();
        vec![
            text("Name of this computer:").margins(14.0, 0.0, 4.0, 0.0),
            row([field]).align_self(Align::Start),
            spacer(),
            separator(),
            buttons([
                button("welcome.back", "< Back").on_escape().disabled(busy),
                button("welcome.create", "Start fresh")
                    .on_return()
                    .disabled(!welcome.can_create()),
            ])
            .margins(11.0, 0.0, 0.0, 0.0),
        ]
    }

    /// What this page is about, or in its place what is going on or went wrong. So the window keeps its size.
    fn message(&self, usual: &str) -> View {
        let welcome = &self.welcome;
        let message = |words: &str| label("welcome.message", words).wrapped();
        let says = match (welcome.working(), welcome.trouble()) {
            (Some(working), _) => message(working).value("busy"),
            (None, Some(trouble)) => row([
                icon("warning", 16.0).align_self(Align::Start),
                message(&trouble).value("wrong").grow(),
            ])
            .gap(6.0),
            (None, None) => message(usual),
        };
        // Room for two lines, so that nothing below moves when it is one.
        column([says]).min_height(32.0).margins(6.0, 0.0, 0.0, 0.0)
    }
}

/// How wide the list of steps is.
const STEPS: f32 = 128.0;

/// The sign before a step: a tick when it is done, and an arrow at the one to do now.
#[derive(Debug, PartialEq)]
struct Sign {
    now: bool,
    done: bool,
}

impl Control for Sign {
    fn draw(&self, cx: &mut DrawCx) {
        let sign: &[&str] = match self {
            Sign { now: true, .. } => signs::RIGHT,
            Sign { done: true, .. } => signs::TICK,
            _ => return,
        };
        let rect = cx.rect();
        let at = |length: usize, room: i32| (room - cx.px(length as f32)) / 2;
        let left = rect.x + at(sign[0].len(), rect.width);
        let top = rect.y + at(sign.len(), rect.height);
        let ink = cx.ink();
        cx.pixels(sign, Point::new(left, top), ink);
    }
}

impl App for WelcomeWindow {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        if self.closed {
            return vec![];
        }
        // A long reason needs more room than the design has.
        let width = Extent::FitHeight(Look::built_in().size.open.welcome[0]);
        let mut window = WindowSpec::new(WINDOW, TITLE, 0.0, 0.0);
        window.size = width;
        window.resizable = false;
        vec![window]
    }

    fn view(&self, _: &str, cx: &ViewCx) -> View {
        let welcome = &self.welcome;
        let (greeting, about, page) = match welcome.page() {
            Page::Choose => (
                format!("Hello, {}", welcome.person.name),
                NO_PROFILE,
                self.choices(),
            ),
            Page::Name => (
                "What is this computer called?".into(),
                "The name tells your computers apart, here and in the network.",
                self.naming(),
            ),
        };
        let greeting = label("welcome.greeting", greeting).text(Type::Title);
        let above = [greeting, self.message(about)];
        row([
            row([self.steps()])
                .surface(Part::Sunk)
                .align(Align::Stretch),
            column(above.into_iter().chain(page)).grow(),
        ])
        .align(Align::Stretch)
        .gap(16.0)
        .paddings(12.0, 14.0, 12.0, 12.0)
        .min_height(cx.look().size.open.welcome[1])
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let next = match (event.id.as_str(), event.what) {
            ("welcome.start-fresh", What::Activate) => self.welcome.start_fresh(),
            ("welcome.open-profile", What::Activate) => self.welcome.open_profile(),
            ("welcome.create", What::Activate) => self.welcome.create(),
            ("welcome.back", What::Activate) => {
                self.welcome.back();
                vec![]
            }
            ("welcome.computer", What::Change(Value::Text(name))) => {
                self.welcome.typing(&name);
                vec![]
            }
            // The close box does nothing, as in the design. Without a profile nothing can be kept, installed or set, and
            // this window is the only place to start one. It goes as soon as there is one.
            _ => vec![],
        };
        self.follow(next, cx);
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        let next = match message {
            Msg::Created(result) => self.welcome.created(result),
            Msg::Opened(result) => {
                self.welcome.opened(result);
                vec![]
            }
            Msg::ProfileIsThere => self.welcome.profile_is_there(),
            Msg::Done => {
                cx.quit();
                vec![]
            }
        };
        self.follow(next, cx);
    }

    fn stays_without_windows(&self) -> bool {
        // It ends by itself, once Explorer has been asked for.
        self.closed
    }

    fn save(&self) -> serde_json::Value {
        serde_json::to_value(self.welcome.save()).unwrap_or_default()
    }
}
