//! Starts by Itself: what was put away at the start of the computer, and what may start (`services/starts`). A click in here is one of the
//! owner, so it asks nobody.

use super::switches;
use crate::desk::Desk;
use crate::page::{Cx, Page, Watch};
use crate::service::Fault;
use crate::view;
use doma_bus::types::{Start, Starts as List};
use doma_bus::{Error, STARTS, StartsProxy};
use doma_profile::Change;
use doma_toolkit::{Columns, Event, Selection, View, ViewCx};
use futures_util::StreamExt;
use std::pin::Pin;
use std::sync::Arc;

pub const SETTING: &str = "security.nothing-by-itself";
/// The first tab, and the second.
pub const AWAY: usize = 0;
pub const ALLOWED: usize = 1;

type Answer<T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send>>;
/// Hears that the list is another one.
pub type Tell = Arc<dyn Fn() + Send + Sync>;

/// What the page asks.
pub trait Service: Send + Sync + 'static {
    fn list(&self) -> Answer<List>;
    fn allow(&self, ids: Vec<String>) -> Answer<()>;
    fn put_away(&self, ids: Vec<String>) -> Answer<()>;
    /// Tells of changes for as long as it runs.
    fn watch(&self, tell: Tell) -> Pin<Box<dyn Future<Output = ()> + Send>>;
}

/// The real one, on the system bus.
#[derive(Debug, Clone, Copy, Default)]
pub struct Bus;

async fn proxy() -> Result<StartsProxy<'static>, Error> {
    Ok(StartsProxy::new(&zbus::Connection::system().await?).await?)
}

fn in_words(error: Error) -> String {
    match error {
        Error::Bus(error) => {
            tracing::warn!("{}: {error}", STARTS.bus);
            "The service that looks after this doesn't answer. Restart the computer and try again."
                .into()
        }
        error => error.to_string(),
    }
}

impl Service for Bus {
    fn list(&self) -> Answer<List> {
        Box::pin(async {
            let list = async { Ok(proxy().await?.list().await?) };
            let list: Result<String, Error> = list.await;
            serde_json::from_str(&list.map_err(in_words)?).map_err(|error| error.to_string())
        })
    }

    fn allow(&self, ids: Vec<String>) -> Answer<()> {
        Box::pin(async {
            let done = async { Ok(proxy().await?.allow(ids).await?) };
            done.await.map_err(in_words)
        })
    }

    fn put_away(&self, ids: Vec<String>) -> Answer<()> {
        Box::pin(async {
            let done = async { Ok(proxy().await?.take_back(ids).await?) };
            done.await.map_err(in_words)
        })
    }

    fn watch(&self, tell: Tell) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        Box::pin(async move {
            let Ok(proxy) = proxy().await else { return };
            let Ok(mut changes) = proxy.receive_starts_changed().await else {
                return;
            };
            while changes.next().await.is_some() {
                tell();
            }
        })
    }
}

pub enum Msg {
    Changed,
    Read(Result<List, String>),
    Done(Result<(), String>),
}

pub struct Starts {
    service: Arc<dyn Service>,
    /// `None` until somebody has answered.
    pub list: Option<List>,
    /// Nobody answers, in a sentence.
    pub gone: Option<String>,
    tab: usize,
    selected: [Option<usize>; 2],
    pub columns: [Option<Columns>; 2],
    /// A click is on its way.
    pub busy: bool,
    watch: Option<Watch>,
}

impl Starts {
    pub fn new(service: Arc<dyn Service>) -> Starts {
        Starts {
            service,
            list: None,
            gone: None,
            tab: AWAY,
            selected: [None, None],
            columns: [None, None],
            busy: false,
            watch: None,
        }
    }

    pub fn lines(&self, tab: usize) -> &[Start] {
        match (&self.list, tab) {
            (Some(list), AWAY) => &list.away,
            (Some(list), _) => &list.allowed,
            (None, _) => &[],
        }
    }

    pub fn selected(&self, tab: usize) -> Option<usize> {
        self.selected[tab].filter(|at| *at < self.lines(tab).len())
    }

    pub fn line(&self, tab: usize) -> Option<&Start> {
        self.lines(tab).get(self.selected(tab)?)
    }

    pub fn select(&mut self, tab: usize, selection: &Selection) {
        self.selected[tab] = selection.single();
    }

    fn read(&mut self, cx: &mut Cx<Msg>) {
        let list = self.service.list();
        cx.ask(async move { Msg::Read(list.await) });
    }

    /// **Allow** on the first tab, and **Put away** on the second.
    pub fn act(&mut self, cx: &mut Cx<Msg>) {
        let tab = self.tab;
        let Some(ids) = self.line(tab).map(|line| line.ids.clone()) else {
            return;
        };
        if self.busy {
            return;
        }
        self.busy = true;
        let done = match tab {
            AWAY => self.service.allow(ids),
            _ => self.service.put_away(ids),
        };
        cx.ask(async move { Msg::Done(done.await) });
    }

    /// Explorer, with the file selected.
    pub fn show_file(&self, cx: &mut Cx<Msg>) {
        if let Some(file) = self.line(self.tab).and_then(|line| line.file.as_ref()) {
            cx.open("explorer", vec![format!("doma:explorer/show/{file}")]);
        }
    }

    pub fn is_on(desk: &Desk) -> bool {
        desk.setup()
            .is_none_or(|setup| setup.security.nothing_by_itself)
    }

    pub fn note(desk: &Desk) -> Option<&'static str> {
        switches::note(desk, SETTING)
    }

    pub fn turn(on: bool, desk: &Desk, cx: &mut Cx<Msg>) {
        cx.apply(vec![Change::Set {
            key: SETTING.into(),
            value: on.into(),
            computers: desk.this_computer(),
        }]);
    }
}

impl Page for Starts {
    type Msg = Msg;

    fn key(&self) -> &'static str {
        "starts"
    }

    fn show(&mut self, _: &Desk, cx: &mut Cx<Msg>) {
        let service = self.service.clone();
        self.watch =
            Some(cx.watch(|sender| service.watch(Arc::new(move || sender.send(Msg::Changed)))));
        self.busy = false;
        self.read(cx);
    }

    fn turned(&mut self, tab: usize, _: &Desk, _: &mut Cx<Msg>) {
        self.tab = tab.min(ALLOWED);
    }

    fn hide(&mut self) {
        self.watch = None;
        self.selected = [None, None];
    }

    fn message(&mut self, message: Msg, _: &Desk, cx: &mut Cx<Msg>) {
        // The window has closed.
        if self.watch.is_none() {
            return;
        }
        match message {
            Msg::Changed => self.read(cx),
            Msg::Read(Ok(list)) => {
                self.gone = None;
                self.list = Some(list);
            }
            Msg::Read(Err(why)) => {
                self.gone = Some(why);
                self.list = None;
            }
            Msg::Done(done) => {
                self.busy = false;
                if let Err(why) = done {
                    cx.report(Fault::new(why));
                }
                self.read(cx);
            }
        }
    }

    fn go_to(&mut self, place: &str, _: &Desk, _: &mut Cx<Msg>) -> Option<String> {
        ["away", "allowed", "on"]
            .contains(&place)
            .then(|| format!("settings.starts.{place}"))
    }

    fn tab_of(&self, place: &str, _: &Desk) -> usize {
        usize::from(place == "allowed")
    }

    fn tabs(&self, _: &Desk) -> &'static [&'static str] {
        &["Put Away", "Allowed"]
    }

    fn view_of(&self, tab: usize, desk: &Desk, cx: &ViewCx) -> View {
        view::starts::view(self, tab.min(ALLOWED), desk, cx)
    }

    fn event(&mut self, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
        view::starts::event(self, event, desk, cx);
    }

    fn row_of(&self, list: &str, name: &str, _: &Desk) -> Option<usize> {
        let tab = usize::from(list == view::starts::ALLOWED_LIST);
        self.lines(tab).iter().position(|line| line.name == name)
    }
}

/// Answers that exist only in memory, for tests and for `DOMA_STARTS=made-up` on a virtual screen.
#[cfg(test)]
pub mod fake {
    use super::*;
    use std::sync::{Mutex, MutexGuard, PoisonError};

    #[derive(Clone, Default)]
    pub struct Fake {
        list: Arc<Mutex<List>>,
        /// The next click doesn't work.
        pub refuses: Option<String>,
    }

    impl Fake {
        pub fn list(&self) -> MutexGuard<'_, List> {
            self.list.lock().unwrap_or_else(PoisonError::into_inner)
        }

        pub fn as_after_a_start() -> Fake {
            let start = |id: &str, name: &str, about: &str, path: &str| Start {
                ids: vec![id.into()],
                name: name.into(),
                about: about.into(),
                path: path.into(),
                file: Some(format!("~/.local/state/doma/put-away/{id}-{name}")),
                when: "2026-12-29T14:10:00Z".into(),
                by: "before".into(),
                ..Start::default()
            };
            let fake = Fake::default();
            *fake.list() = List {
                on: true,
                trouble: false,
                away: vec![
                    start(
                        "1",
                        "nix-update.service",
                        "A service",
                        "~/.config/systemd/user/nix-update.service",
                    ),
                    Start {
                        changed: true,
                        ..start("2", "~/.bashrc", "A file for the terminal", "~/.bashrc")
                    },
                ],
                allowed: vec![
                    start(
                        "3",
                        "A hook of Claude Code",
                        "A setting of Claude Code",
                        "~/.claude/settings.json",
                    ),
                    start("4", "~/.cargo/env", "A script", "~/.cargo/env"),
                ],
            };
            fake
        }
    }

    impl Service for Fake {
        fn list(&self) -> Answer<List> {
            let list = Fake::list(self).clone();
            Box::pin(async { Ok(list) })
        }

        fn allow(&self, ids: Vec<String>) -> Answer<()> {
            if let Some(why) = self.refuses.clone() {
                return Box::pin(async { Err(why) });
            }
            let mut list = Fake::list(self);
            let (gone, stay) = list.away.drain(..).partition(|one| one.ids == ids);
            list.away = stay;
            list.allowed.extend::<Vec<Start>>(gone);
            Box::pin(async { Ok(()) })
        }

        fn put_away(&self, ids: Vec<String>) -> Answer<()> {
            let mut list = Fake::list(self);
            let (gone, stay) = list.allowed.drain(..).partition(|one| one.ids == ids);
            list.allowed = stay;
            list.away.extend::<Vec<Start>>(gone);
            Box::pin(async { Ok(()) })
        }

        fn watch(&self, _: Tell) -> Pin<Box<dyn Future<Output = ()> + Send>> {
            Box::pin(std::future::pending())
        }
    }
}
