//! Doma Update as an app: carries out what the model wants, and shows what it says.

use crate::model::{Button, Link, Model};
use crate::{source, view};
use doma_software::service::{Ask, Services, Told};
use doma_toolkit::{App, AppInfo, Columns, Cx, Event, Start, View, ViewCx, What, WindowSpec};

pub const APP: AppInfo = AppInfo {
    id: "updates",
    name: "Doma Update",
};

/// What comes back from everything that takes time.
pub enum Msg {
    /// The services can be asked from now on.
    Connected(Box<Services>),
    Told(Told),
    Source(Box<source::Msg>),
}

/// The services, or something that stands in for them.
pub trait Outside: 'static {
    /// Begins to listen, once at the start and again if nobody answered.
    fn listen(&mut self, cx: &mut Cx<Msg>);
    /// The services are there.
    fn connected(&mut self, services: Services);
    fn ask(&mut self, ask: Ask, cx: &mut Cx<Msg>);
}

/// The real ones.
#[derive(Default)]
pub struct Desktop {
    services: Option<Services>,
}

impl Outside for Desktop {
    fn listen(&mut self, cx: &mut Cx<Msg>) {
        cx.listen(|sender| {
            let connected = sender.clone();
            Services::attach(
                move |services| connected.send(Msg::Connected(Box::new(services))),
                move |told| sender.send(Msg::Told(told)),
            )
        });
    }

    fn connected(&mut self, services: Services) {
        self.services = Some(services);
    }

    fn ask(&mut self, ask: Ask, cx: &mut Cx<Msg>) {
        match self.services.clone() {
            Some(services) => cx.spawn(async move { Msg::Told(services.answer(ask).await) }),
            // There was no bus. Maybe there is one now, and then everything is asked again.
            None => self.listen(cx),
        }
    }
}

pub struct UpdatesApp {
    pub(crate) model: Model,
    pub(crate) source: source::Source,
    pub(crate) comparison: Option<usize>,
    pub(crate) columns: Columns,
    outside: Box<dyn Outside>,
}

impl UpdatesApp {
    /// The real one: `doma_toolkit::run_once(APP, UpdatesApp::new)`.
    pub fn new(start: Start, cx: &mut Cx<Msg>) -> UpdatesApp {
        UpdatesApp::with_source(Desktop::default(), source::Source::desktop(), start, cx)
    }

    /// With other services, for tests.
    pub fn with(outside: impl Outside, start: Start, cx: &mut Cx<Msg>) -> UpdatesApp {
        Self::with_source(outside, source::Source::default(), start, cx)
    }

    /// A source and the profile service can both be supplied by the harness.
    pub fn with_source(
        outside: impl Outside,
        source: source::Source,
        start: Start,
        cx: &mut Cx<Msg>,
    ) -> UpdatesApp {
        let mut app = UpdatesApp {
            model: Model::start(start.saved),
            source,
            comparison: None,
            columns: view::columns(),
            outside: Box::new(outside),
        };
        app.set_preferences(cx);
        app.outside.listen(cx);
        app
    }

    /// The next window begins from the beginning. One that is only replaced goes on where this one was.
    fn close(&mut self, cx: &mut Cx<Msg>) {
        self.model.close();
        cx.quit();
    }

    fn carry_out(&mut self, cx: &mut Cx<Msg>) {
        for ask in self.model.asks() {
            self.outside.ask(ask, cx);
        }
    }
}

impl App for UpdatesApp {
    type Msg = Msg;
    const PREFERENCES: &'static str = "updates";

    fn preferences(&self) -> serde_json::Value {
        serde_json::json!(self.model.choices)
    }

    fn set_preferences(&mut self, cx: &mut Cx<Msg>) {
        self.model.choices = cx.preferences_as();
    }

    fn windows(&self) -> Vec<WindowSpec> {
        view::windows(self)
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        view::view(self, window, cx)
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        if event.window == view::MAIN && self.source.event(&event, cx) {
            self.comparison = None;
            return;
        }
        let model = &mut self.model;
        let button = |id: &str| {
            const ALL: [Button; 10] = [
                Button::Install,
                Button::Stop,
                Button::Finish,
                Button::TryAgain,
                Button::LookAgain,
                Button::AskAgain,
                Button::Undo,
                Button::Restart,
                Button::Later,
                Button::Close,
            ];
            ALL.into_iter()
                .find(|button| view::button_of(*button).0 == id)
        };
        match (event.id.as_str(), &event.what) {
            ("", What::Close | What::Cancel) if event.window == view::QUESTION => model.dismiss(),
            ("", What::Close | What::Cancel) if event.window == view::ALERT => model.answer(""),
            (id, What::Activate) if event.window == view::ALERT => model.answer(id),
            ("", What::Close | What::Cancel) => return self.close(cx),
            (view::COMPARISON, What::Select(selection)) => self.comparison = selection.lead,
            (view::COMPARISON, What::Columns(columns)) => self.columns = columns.clone(),
            (view::LIST, What::Select(selection)) => {
                if let Some(row) = selection.lead {
                    model.select(row);
                }
            }
            ("updates.details", What::Activate) => {
                model.fold();
                self.comparison = None;
                cx.preferences_changed();
            }
            ("updates.check", What::Activate) => model.look(),
            ("updates.compile", What::Activate) => model.follow(Link::Compile),
            ("updates.storage", What::Activate) => model.follow(Link::Storage),
            ("updates.news", What::Activate) => model.open_page(),
            ("updates.history", What::Activate) => model.open_history(),
            ("alert.cancel", What::Activate) => model.dismiss(),
            ("alert.keep-this-version", What::Activate) => model.keep_version(),
            (id, What::Activate) => match button(id) {
                Some(Button::Later | Button::Close) => return self.close(cx),
                Some(button) => model.press(button),
                None => {}
            },
            _ => {}
        }
        self.carry_out(cx);
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::Connected(services) => self.outside.connected(*services),
            Msg::Told(told) => {
                self.source.told(&told, &mut self.model, cx);
                self.model.told(told);
            }
            Msg::Source(msg) => self.source.message(*msg, &mut self.model, cx),
        }
        if self.source.can_look_automatically() {
            self.model.look_once(cx.now());
        }
        self.carry_out(cx);
    }

    fn row_of(&self, _: &str, list: &str, name: &str) -> Option<usize> {
        let name = name.strip_prefix("updates.item.").unwrap_or(name);
        (list == view::LIST).then(|| self.model.row_of(name))?
    }

    fn save(&self) -> serde_json::Value {
        self.model.save()
    }
}
