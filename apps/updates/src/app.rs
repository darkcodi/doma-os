//! Doma Update as an app: carries out what the model wants, and shows what it says.

use crate::model::Model;
use crate::view;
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
    pub(crate) columns: Columns,
    outside: Box<dyn Outside>,
}

impl UpdatesApp {
    /// The real one: `doma_toolkit::run_once(APP, UpdatesApp::new)`.
    pub fn new(start: Start, cx: &mut Cx<Msg>) -> UpdatesApp {
        UpdatesApp::with(Desktop::default(), start, cx)
    }

    /// With other services, for tests.
    pub fn with(outside: impl Outside, start: Start, cx: &mut Cx<Msg>) -> UpdatesApp {
        let columns = start.saved.as_ref().map(|saved| &saved["columns"]);
        let mut app = UpdatesApp {
            columns: view::columns().restored(columns.unwrap_or_default()),
            model: Model::start(start.saved),
            outside: Box::new(outside),
        };
        app.outside.listen(cx);
        app
    }

    fn carry_out(&mut self, cx: &mut Cx<Msg>) {
        for ask in self.model.asks() {
            self.outside.ask(ask, cx);
        }
    }
}

impl App for UpdatesApp {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        view::windows(self)
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        view::view(self, window, cx)
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let model = &mut self.model;
        match (event.id.as_str(), &event.what) {
            ("", What::Close) if event.window == view::MAIN => return cx.quit(),
            ("", What::Close | What::Cancel) if event.window == view::QUESTION => model.dismiss(),
            (view::LIST, What::Select(selection)) => {
                if let Some(row) = selection.lead {
                    model.select(row);
                }
            }
            (view::LIST, What::Columns(columns)) => self.columns = columns.clone(),
            ("updates.close", What::Activate) => return cx.quit(),
            ("updates.about", What::Activate) => model.open_about(),
            ("updates.check", What::Activate) => model.check(),
            ("updates.stop", What::Activate) => model.stop(),
            (
                "updates.install" | "updates.build" | "updates.activate" | "updates.retry",
                What::Activate,
            ) => model.main(),
            ("updates.undo", What::Activate) => model.undo(),
            ("updates.history", What::Activate) => model.open_history(),
            ("updates.try-again", What::Activate) => model.try_service_again(),
            ("alert.cancel", What::Activate) => model.dismiss(),
            ("alert.keep-this-version", What::Activate) => model.keep_version(),
            _ => {}
        }
        self.carry_out(cx);
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::Connected(services) => self.outside.connected(*services),
            Msg::Told(told) => self.model.told(told),
        }
        self.carry_out(cx);
    }

    fn row_of(&self, _: &str, list: &str, name: &str) -> Option<usize> {
        let name = name.strip_prefix("updates.item.").unwrap_or(name);
        (list == view::LIST).then(|| self.model.row_of(name))?
    }

    fn save(&self) -> serde_json::Value {
        let mut saved = self.model.save();
        saved["columns"] = self.columns.saved();
        saved
    }
}
