//! The welcome window as an app: carries out what [`Welcome`] decides, and shows it.

use crate::naming;
use crate::service::{Answer, OPEN_PROFILE, Service};
use crate::welcome::{Do, Page, Trouble, Welcome};
use doma_lock::person::{Person, System, state_folder};
use doma_look::size::WindowSize;
use doma_toolkit::{
    Align, App, AppInfo, Cx, Event, Extent, Icon, Look, Paint, Part, Start, Type, Value, View,
    ViewCx, What, WindowSpec, button, column, icon, icon_as, label, row, separator, spacer, text,
    text_field,
};
use std::sync::Arc;

pub const INFO: AppInfo = AppInfo {
    id: "welcome",
    name: "Welcome to Doma",
};

const WINDOW: &str = "welcome";
const TITLE: &str = "Welcome to Doma";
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

    fn choices(&self, cx: &ViewCx) -> Vec<View> {
        let welcome = &self.welcome;
        let choice = |id: &str, picture: &str, title: &str, about: &str, words: &str| {
            row([
                icon(picture, 40.0),
                column([text(title).strong(), text(about).soft()]).grow(),
                button(id, words).width(118).disabled(welcome.is_busy()),
            ])
            .gap(13)
            .paddings(10, 0, 10, 0)
        };
        vec![
            self.greeting(format!("Hello, {}", welcome.person.name)),
            self.message(cx, NO_PROFILE),
            separator(),
            choice(
                "welcome.start-fresh",
                "software",
                "Start fresh",
                "A plain desktop. You add what you need.",
                "Start fresh",
            ),
            separator(),
            choice(
                "welcome.open-profile",
                "toml",
                "Open a profile",
                "From your repository, a file or a link.",
                "Open a profile…",
            ),
        ]
    }

    fn naming(&self, cx: &ViewCx) -> Vec<View> {
        let welcome = &self.welcome;
        let busy = welcome.is_busy();
        vec![
            self.greeting("What is this computer called?".into()),
            self.message(
                cx,
                "The name tells your computers apart, here and in the network.",
            ),
            separator(),
            text_field("welcome.computer", welcome.typed())
                .name("Name of this computer")
                .invalid(welcome.trouble().is_some())
                // Typing replaces the suggestion.
                .select(0..welcome.typed().len())
                .width(240)
                .align_self(Align::Start)
                .margins(14, 0, 14, 1)
                .disabled(busy)
                .first_focus(),
            spacer(),
            row([
                spacer(),
                button("welcome.back", "Back").on_escape().disabled(busy),
                button("welcome.create", "Start fresh")
                    .on_return()
                    .disabled(!welcome.can_create()),
            ])
            .gap(cx.look().size.button.between)
            .paddings(0, 0, 6, 0),
        ]
    }

    fn greeting(&self, words: String) -> View {
        label("welcome.greeting", words).text(Type::Welcome)
    }

    /// What this page is about, or in its place what is going on or went wrong. So the window keeps its size.
    fn message(&self, _: &ViewCx, usual: &str) -> View {
        let welcome = &self.welcome;
        let message = |words: &str| label("welcome.message", words).wrapped();
        match (welcome.working(), welcome.trouble()) {
            (Some(working), _) => message(working).value("busy").soft(),
            (None, Some(trouble)) => message(&trouble).value("wrong").ink(Paint::No),
            (None, None) => message(usual),
        }
        .margins(3, 0, 8, 0)
    }
}

/// What the frame of a window takes away, from both sides.
fn frame(sizes: &WindowSize) -> f32 {
    2.0 * (sizes.border + sizes.frame + sizes.well)
}

impl App for WelcomeWindow {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        if self.closed {
            return vec![];
        }
        let sizes = &Look::built_in().size;
        let mut window = WindowSpec::framed(WINDOW, TITLE, sizes.open.welcome);
        window.resizable = false;
        if let (Extent::Framed(..), true) = (window.size, self.welcome.trouble().is_some()) {
            // A long reason needs more room than the design has.
            window.size = Extent::FitHeight(sizes.open.welcome[0] - frame(&sizes.window));
        }
        vec![window]
    }

    fn view(&self, _: &str, cx: &ViewCx) -> View {
        let sizes = &cx.look().size;
        let body = match self.welcome.page() {
            Page::Choose => self.choices(cx),
            Page::Name => self.naming(cx),
        };
        let house = icon_as(Icon {
            name: "doma".into(),
            size: 64.0,
            temporary: false,
            dims: false,
        });
        let strip = View::new()
            .surface(Part::AlertStrip)
            .width(sizes.alert.strip_wide)
            .rigid()
            .child(house.at(16, sizes.alert.icon_top));
        row([strip, column(body).paddings(18, 18, 12, 36).grow()])
            .align(Align::Stretch)
            .min_height(sizes.open.welcome[1] - frame(&sizes.window))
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
