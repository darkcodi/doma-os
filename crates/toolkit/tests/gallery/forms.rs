//! The page of the gallery with everything a person fills in and answers. The tests in `tests/forms.rs` use it too.

use std::time::Duration;

use doma_toolkit::*;

pub const LIGHTS: [&str; 3] = ["Off", "Warm", "Warmer"];
pub const RATES: [&str; 3] = ["60 Hz", "75 Hz", "144 Hz"];

pub struct Forms {
    pub wifi: bool,
    pub share: bool,
    pub light: usize,
    pub rate: usize,
    pub app: Option<usize>,
    pub volume: f64,
    pub speed: f64,
    pub done: f64,
    pub question: bool,
    pub trial: Option<Countdown>,
    pub page: usize,
    pub tab: usize,
    pub side: f32,
    /// The parent window of the dialogs.
    pub window: &'static str,
    /// What the app was told, for tests.
    pub heard: Vec<String>,
}

pub enum Msg {
    Tick,
}

impl Forms {
    pub fn in_window(window: &'static str) -> Forms {
        Forms {
            wifi: true,
            share: false,
            light: 1,
            rate: 2,
            app: None,
            volume: 0.4,
            speed: 5.0,
            done: 0.42,
            question: false,
            trial: None,
            page: 0,
            tab: 0,
            side: 140.0,
            window,
            heard: Vec::new(),
        }
    }

    pub fn page(&self) -> View {
        let radios = LIGHTS.iter().enumerate().map(|(at, name)| {
            radio(
                format!("forms.light.{}", name.to_lowercase()),
                *name,
                at == self.light,
            )
        });
        column([
            switch("forms.wifi", "Wi-Fi", self.wifi).first_focus(),
            group(
                "forms.screen",
                "1: Studio display",
                [form([
                    line(
                        "Resolution",
                        row([
                            drop_down("forms.resolution", Some(0), ["2560 × 1440", "1920 × 1080"]),
                            text("at").soft(),
                            drop_down("forms.rate", Some(self.rate), RATES).name("Rate"),
                        ])
                        .gap(8.0),
                    ),
                    line(
                        "Opens",
                        drop_down(
                            "forms.app",
                            self.app,
                            [
                                Choice::new("Explorer").icon("explorer"),
                                Choice::new("Terminal").icon("terminal"),
                                Choice::new("Blender").icon("blender").disabled(true),
                            ],
                        )
                        .unchosen("Choose an app")
                        .min_width(190.0),
                    ),
                    line(text("Address").soft(), "192.168.1.24"),
                ])],
            ),
            group(
                "forms.night",
                "Night light",
                [row([
                    radios_across("forms.light", "Night light", radios),
                    spacer(),
                    text("From sunset to sunrise").soft(),
                ])
                .align(Align::Baseline)],
            ),
            group(
                "forms.numbers",
                "Numbers",
                [form([
                    line(
                        "Volume",
                        slider("forms.volume", "", self.volume, 0.0..=1.0).grow(),
                    ),
                    line(
                        "Speed",
                        slider("forms.speed", "", self.speed, 1.0..=9.0)
                            .steps(1.0)
                            .grow(),
                    ),
                    line(
                        "Off",
                        slider("forms.off", "", 0.3, 0.0..=1.0)
                            .disabled(true)
                            .grow(),
                    ),
                    line("Building", progress("forms.progress", "", self.done).grow()),
                ])],
            ),
            check_box(
                "forms.share",
                RichText::new()
                    .plain("thinkpad")
                    .soft("  Arrives when it gets the changes"),
                self.share,
            ),
            check_box("forms.never", "Turned off", true).disabled(true),
            radio("forms.lonely", "Turned off as well", true).disabled(true),
            spacer(),
            buttons([
                button("forms.ask", "Ask…"),
                button("forms.try", "Try the layout…"),
            ]),
        ])
        .gap(10.0)
        .paddings(12.0, 14.0, 12.0, 14.0)
    }

    /// Pages, tabs, a bar that divides, and places with nothing to show.
    pub fn arranged(&self, cx: &ViewCx) -> View {
        let list = pages(
            "forms.pages",
            "Pages",
            self.page,
            [
                Choice::new("Wi-Fi").id("forms.page.wifi").icon("wifi"),
                Choice::new("Bluetooth")
                    .id("forms.page.bluetooth")
                    .icon("bluetooth"),
                Choice::new("Displays")
                    .id("forms.page.displays")
                    .icon("displays"),
            ],
            cx,
        );
        let sunk = |view: View| view.surface(Part::Sunk);
        let divided = row([
            sunk(empty(
                "forms.empty",
                "Nothing here",
                "What you keep shows up here.",
            ))
            .width(self.side)
            .share(0.0)
            .rigid(),
            splitter("forms.split", self.side, 90.0..=220.0),
            sunk(problem(
                "forms.problem",
                "The list can't be read",
                "It is made again with the next update.",
                button("forms.again", "Try again").tooltip("Reads the list once more"),
            )),
        ])
        .align(Align::Stretch)
        .padding(10.0)
        .grow();
        let page = if self.tab == 0 {
            divided
        } else {
            column([text("The second page")]).padding(10.0)
        };
        row([
            list,
            tabs(
                "forms.tabs",
                self.tab,
                [
                    "First".into(),
                    "Second".into(),
                    Choice::new("Off").disabled(true),
                    "Last".into(),
                ],
                page,
            )
            .margins(9.0, 9.0, 9.0, 9.0),
        ])
        .align(Align::Stretch)
    }

    pub fn dialogs(&self) -> Vec<WindowSpec> {
        let question = self
            .question
            .then(|| WindowSpec::alert("forms.question", "Move to Trash", self.window));
        let trial = self
            .trial
            .map(|_| WindowSpec::alert("forms.trial", "New display layout", self.window));
        question.into_iter().chain(trial).collect()
    }

    pub fn dialog(&self, window: &str) -> Option<View> {
        match window {
            "forms.question" => Some(alert(
                "forms.question",
                "warn",
                "Delete “studio-notes.txt” for good?",
                "It was never kept, so no snapshot has a copy of it.",
                [
                    button("forms.question.cancel", "Cancel").on_escape(),
                    button("forms.question.delete", "Delete").on_return(),
                ],
            )),
            "forms.trial" => {
                let left = self.trial?;
                Some(countdown(
                    "forms.trial",
                    "display",
                    "Keep this layout?",
                    format!("The previous one returns in {}.", left.words()),
                    left,
                    [
                        button("forms.trial.back", "Go back").on_escape(),
                        button("forms.trial.keep", "Keep this layout").on_return(),
                    ],
                ))
            }
            _ => None,
        }
    }

    pub fn event<M: From<Msg> + Send + 'static>(&mut self, event: &Event, cx: &mut Cx<M>) {
        self.heard.push(format!("{} {:?}", event.id, event.what));
        match (event.id.as_str(), &event.what) {
            ("forms.wifi", What::Change(Value::Bool(on))) => self.wifi = *on,
            ("forms.share", What::Change(Value::Bool(on))) => self.share = *on,
            ("forms.rate", What::Change(Value::Choice(at))) => self.rate = *at,
            ("forms.app", What::Change(Value::Choice(at))) => self.app = Some(*at),
            ("forms.volume", What::Change(Value::Number(to))) => self.volume = *to,
            ("forms.speed", What::Change(Value::Number(to))) => self.speed = *to,
            ("forms.pages", What::Select(rows)) => self.page = rows.single().unwrap_or(self.page),
            ("forms.tabs", What::Change(Value::Choice(at))) => self.tab = *at,
            ("forms.split", What::Change(Value::Number(width))) => self.side = *width as f32,
            ("forms.ask", What::Activate) => self.question = true,
            ("forms.try", What::Activate) => {
                self.trial = Some(Countdown::new(15));
                cx.after(Duration::from_secs(1), Msg::Tick.into());
            }
            ("forms.question.cancel" | "forms.question.delete", What::Activate) => {
                self.question = false;
            }
            ("forms.trial.back" | "forms.trial.keep", What::Activate) => self.trial = None,
            ("", What::Close) if event.window == "forms.question" => self.question = false,
            ("", What::Close) if event.window == "forms.trial" => self.trial = None,
            ("", What::Close) => cx.quit(),
            (id, What::Change(Value::Bool(true))) => {
                let chosen = LIGHTS
                    .iter()
                    .position(|name| id == format!("forms.light.{}", name.to_lowercase()));
                self.light = chosen.unwrap_or(self.light);
            }
            _ => {}
        }
    }

    pub fn tick<M: From<Msg> + Send + 'static>(&mut self, cx: &mut Cx<M>) {
        if self.trial.as_mut().is_some_and(Countdown::tick) {
            cx.after(Duration::from_secs(1), Msg::Tick.into());
        } else {
            self.trial = None;
        }
    }
}

impl App for Forms {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        let mut windows = vec![
            WindowSpec::new("arranged", "Pages", 620.0, 280.0).min_size(620.0, 280.0),
            WindowSpec::new("forms", "Forms", 502.0, 500.0).min_size(502.0, 500.0),
        ];
        windows.extend(self.dialogs());
        windows
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        match window {
            "arranged" => self.arranged(cx),
            _ => self.dialog(window).unwrap_or_else(|| self.page()),
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        Forms::event(self, &event, cx);
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::Tick => self.tick(cx),
        }
    }
}
