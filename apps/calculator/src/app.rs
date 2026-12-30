//! Calculator as an app: a click or a key becomes a button, and the display follows.

use crate::keys::button_for;
use crate::model::{Button, Calculator};
use crate::view::{self, MAIN};
use doma_numbers::Notation;
use doma_toolkit::*;
use serde::{Deserialize, Serialize};
use std::time::Duration;

pub const APP: AppInfo = AppInfo {
    id: "calculator",
    name: "Calculator",
};

/// How long a key of the calculator looks pressed after one of the keyboard was. Just long enough to be seen.
const DOWN: Duration = Duration::from_millis(100);

pub struct CalculatorApp {
    pub(crate) model: Calculator,
    pub(crate) notation: Notation,
    pub(crate) grouping: bool,
    /// What a key of the keyboard pressed last, as long as that shows.
    down: Option<Button>,
    /// How many keys were pressed.
    presses: u64,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Choices {
    digit_grouping: bool,
}

pub enum Msg {
    /// The key with this number comes up again, unless another one came after it.
    Up(u64),
    AboutOpened(zbus::Result<u32>),
}

impl CalculatorApp {
    pub fn new(start: Start, cx: &mut Cx<Msg>) -> CalculatorApp {
        CalculatorApp::with(Notation::here(), start, cx)
    }

    pub fn with(notation: Notation, _: Start, cx: &mut Cx<Msg>) -> CalculatorApp {
        CalculatorApp {
            model: Calculator::new(notation),
            notation,
            grouping: cx.preferences_as::<Choices>().digit_grouping,
            down: None,
            presses: 0,
        }
    }

    pub(crate) fn is_down(&self, button: Button) -> bool {
        self.down == Some(button)
    }

    fn key(&mut self, button: Button, cx: &mut Cx<Msg>) {
        self.model.press(button);
        self.down = Some(button);
        self.presses += 1;
        cx.after(DOWN, Msg::Up(self.presses));
    }
}

async fn open_about() -> zbus::Result<u32> {
    let bus = zbus::Connection::session().await?;
    let session = doma_bus::SessionProxy::new(&bus).await?;
    session.open("about", &[], "").await
}

impl App for CalculatorApp {
    type Msg = Msg;
    const PREFERENCES: &'static str = APP.id;

    fn preferences(&self) -> serde_json::Value {
        serde_json::to_value(Choices {
            digit_grouping: self.grouping,
        })
        .unwrap_or_default()
    }

    fn set_preferences(&mut self, cx: &mut Cx<Msg>) {
        self.grouping = cx.preferences_as::<Choices>().digit_grouping;
    }

    fn windows(&self) -> Vec<WindowSpec> {
        vec![WindowSpec {
            size: Extent::Fit,
            min_size: (0.0, 0.0),
            resizable: false,
            ..WindowSpec::new(MAIN, APP.name, 0.0, 0.0)
        }]
    }

    fn view(&self, _: &str, cx: &ViewCx) -> View {
        view::main_view(self, cx)
    }

    fn menu(&self, _: &str, id: &str) -> Vec<MenuItem> {
        match id {
            view::DISPLAY => view::edit_menu(self),
            _ => Vec::new(),
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        match (event.id.as_str(), event.what) {
            (view::COPY, What::Activate) => {
                if let Some(number) = self.model.copy() {
                    cx.copy(number);
                }
            }
            (view::PASTE, What::Activate) => cx.paste(MAIN, view::DISPLAY),
            (view::DISPLAY, What::Paste(text)) => self.model.paste(&text),
            (view::GROUPING, What::Activate) => {
                self.grouping = !self.grouping;
                cx.preferences_changed();
            }
            (view::ABOUT, What::Activate) => {
                cx.spawn(async { Msg::AboutOpened(open_about().await) });
            }
            (id, What::Activate) => {
                if let Some(button) = view::button_of(id) {
                    self.model.press(button);
                }
            }
            (_, What::Key(press)) => {
                if let Some(button) = button_for(&press) {
                    self.key(button, cx);
                }
            }
            (_, What::Cancel) => self.key(Button::Clear, cx),
            (_, What::Close) => cx.quit(),
            _ => {}
        }
    }

    fn message(&mut self, message: Msg, _: &mut Cx<Msg>) {
        match message {
            Msg::Up(press) if press == self.presses => self.down = None,
            Msg::Up(_) => {}
            Msg::AboutOpened(Ok(_)) => {}
            Msg::AboutOpened(Err(error)) => {
                tracing::warn!("System Properties can't be opened: {error}")
            }
        }
    }
}
