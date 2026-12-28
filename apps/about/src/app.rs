//! System Properties as an app: windows, and what a click means to the model.

use crate::ask::Ticket;
use crate::link::{Back, Link};
use crate::model::{About, Act, Effect, Key as Which, Saved, Source, Tab};
use crate::offers::{self, Offers};
use crate::sheet;
use crate::single::Call;
use crate::ui;
use crate::view::{self, Beside, ids, windows};
use doma_hardware::Machine;
use doma_toolkit::*;
use serde_json::Value as Json;

pub const APP: AppInfo = AppInfo {
    id: "about",
    name: "System Properties",
};

/// In front of the number of a line in the menu of versions.
const VERSION: &str = "about.versions.";

/// The address other programs open this app with: `doma:sources?open=https://…`.
const ADDRESS: &str = "doma:sources";

/// And this one names one of the tabs: `doma:system/hardware`.
const SYSTEM: &str = "doma:system";

// There is one at a time, and it is moved twice.
#[allow(clippy::large_enum_variant)]
pub enum Msg {
    Back(Back),
    Machine(Box<Machine>),
    Offered(Ticket, offers::Reply),
}

pub struct AboutApp {
    about: About,
    link: Link<Msg>,
    offers: Offers,
    beside: Beside,
    /// The question for an address is open.
    asking: bool,
    /// When somebody last did something, for the menu of versions.
    now: jiff::ZonedDateTime,
    /// Says what this computer is. Asked once each time a window opens that shows it.
    look: fn() -> Machine,
    has_looked: bool,
}

/// The tab of System Properties that is asked for.
fn asked_system(args: &[String]) -> Option<Tab> {
    let rest = args.iter().find_map(|arg| arg.strip_prefix(SYSTEM))?;
    Some(Tab::named(rest.trim_matches('/')).unwrap_or_default())
}

/// What another program wants to open, if that is why this one was started.
fn asked_for(args: &[String]) -> Option<String> {
    let rest = args.iter().find_map(|arg| arg.strip_prefix(ADDRESS))?;
    let query = rest.strip_prefix('?').unwrap_or_default();
    let open = query.split('&').find_map(|part| part.strip_prefix("open="));
    Some(decoded(open.unwrap_or_default()))
}

/// `%20` is a blank. What isn't written like that stays as it is.
fn decoded(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((first, more)) = rest.split_first() {
        let code = more.get(..2).filter(|_| *first == b'%');
        let code = code.and_then(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok());
        match code {
            Some(byte) => {
                bytes.push(byte);
                rest = &more[2..];
            }
            None => {
                bytes.push(*first);
                rest = more;
            }
        }
    }
    String::from_utf8(bytes).unwrap_or_else(|_| text.into())
}

impl AboutApp {
    /// Opens the window at once. Everything it shows comes later.
    pub fn start(start: Start, cx: &mut Cx<Msg>) -> AboutApp {
        let link = Link::to_the_bus(APP.id, cx, Msg::Back);
        AboutApp::with(link, Offers::on_the_bus(), Machine::look, start, cx)
    }

    pub fn with(
        link: Link<Msg>,
        offers: Offers,
        look: fn() -> Machine,
        start: Start,
        cx: &mut Cx<Msg>,
    ) -> AboutApp {
        let saved: Option<Saved> = start.saved.is_some().then(|| start.saved_as());
        let mut app = AboutApp {
            about: About::new(saved, asked_for(&start.args)),
            link,
            offers,
            beside: Beside::default(),
            asking: false,
            now: cx.now().clone(),
            look,
            has_looked: false,
        };
        if let Some(tab) = asked_system(&start.args) {
            app.about.open_at(tab);
        }
        app.carry(cx);
        app
    }

    /// Does what the model left to do.
    fn carry(&mut self, cx: &mut Cx<Msg>) {
        self.link.send(self.about.take_asks(), cx);
        for effect in self.about.take_effects() {
            match effect {
                Effect::Ask(ticket, ask) => {
                    let offers = self.offers.clone();
                    cx.spawn(async move { Msg::Offered(ticket, offers.answer(ask).await) });
                }
            }
        }
        let shows_it = self.about.is_about_open();
        if shows_it && !self.has_looked {
            let look = self.look;
            cx.work(move || Msg::Machine(Box::new(look())));
        }
        self.has_looked = shows_it;
        self.beside
            .at
            .retain(|key, _| self.about.review(*key).is_some());
        // The keyboard would otherwise be where it was the last time, on a button.
        let asking = self.about.dialog().is_some() || self.about.origin().is_some();
        if asking && !self.asking {
            match self.about.origin() {
                Some(dialog) => cx.focus(windows::ORIGIN, view::radio_of(dialog.source)),
                None => cx.focus(windows::SOURCE, ids::ADDRESS),
            }
        }
        self.asking = asking;
        if self.about.is_over() {
            cx.quit();
        }
    }

    /// The window a key belongs to: `use-3` is about review 3.
    fn key_of(window: &str) -> Option<Which> {
        window.rsplit_once('-')?.1.parse().ok()
    }

    fn act_for(&self, event: &Event) -> Option<Act> {
        let id = event.id.as_str();
        let window = event.window.as_str();
        let key = AboutApp::key_of(window).unwrap_or_default();
        if window == windows::CHOOSER {
            let chooser = self.about.chooser()?;
            return ui::chooser_event(chooser, id, &event.what).map(Act::Chooser);
        }
        match &event.what {
            // A radio button tells only that it is on now.
            What::Activate | What::Change(Value::Bool(_)) => {}
            What::Change(Value::Text(text)) if id == ids::ADDRESS => {
                return Some(Act::Address(text.clone()));
            }
            What::Submit if id == ids::ADDRESS => return Some(Act::Go),
            What::Change(Value::Text(text)) if id == ids::NAME => {
                return Some(Act::TypeName(text.clone()));
            }
            What::Submit if id == ids::NAME => return Some(Act::Rename),
            What::Cancel if id == ids::NAME => return Some(Act::ForgetName),
            What::Change(Value::Text(text)) if id == ids::REPOSITORY => {
                return Some(Act::Repository(text.clone()));
            }
            What::Submit | What::Leave if id == ids::REPOSITORY => {
                return Some(Act::RepositoryDone);
            }
            What::Change(Value::Text(text)) if id == ids::FOLDER_PATH => {
                return Some(Act::Folder(text.clone()));
            }
            What::Submit if id == ids::FOLDER_PATH => return Some(Act::UseSource),
            What::Change(Value::Choice(at)) if matches!(id, ids::BRANCH | ids::THEIR_BRANCH) => {
                return Some(Act::Branch(*at));
            }
            What::Change(Value::Choice(at)) if id == ids::TABS => {
                return Some(Act::Show(*Tab::ALL.get(*at)?));
            }
            What::Close => {
                return Some(if window == windows::SOURCE {
                    Act::CloseSource
                } else if window == windows::ORIGIN {
                    Act::CloseOrigin
                } else if window.starts_with(windows::USE) {
                    Act::CloseUse(key)
                } else {
                    Act::CloseAbout
                });
            }
            _ => return None,
        }
        if let Some(name) = id.strip_prefix(ids::COMPUTER) {
            return Some(Act::Computer(name.into()));
        }
        if let Some(at) = id.strip_prefix(VERSION) {
            let version = self
                .about
                .versions(&self.now)
                .into_iter()
                .nth(at.parse().ok()?);
            return Some(Act::Version(version?.build?));
        }
        Some(match id {
            ids::CHANGE_BUILD => Act::ChangeBuild,
            ids::ACTIVATE => Act::Activate,
            ids::TRY_AGAIN => Act::TryAgain,
            ids::FOLDER_BROWSE => Act::Browse,
            ids::CANCEL => Act::CloseSource,
            ids::GO => Act::Go,
            ids::OFFICIAL => Act::Source(Source::Releases),
            ids::MAIN => Act::Source(Source::Branch),
            ids::FORK => Act::Source(Source::ForkReleases),
            ids::FORK_MAIN => Act::Source(Source::ForkBranch),
            ids::FOLDER => Act::Source(Source::Folder),
            ids::ORIGIN_CANCEL => Act::CloseOrigin,
            ids::USE_ORIGIN => Act::UseSource,
            ids::VERSIONS => Act::Versions,
            ids::CHECK => Act::Check,
            ids::UPDATE => Act::Update,
            ids::STOP => Act::StopUpdate,
            ids::CLOSE => Act::CloseAbout,
            ids::NEW_VERSION => Act::Show(Tab::Updates),
            ids::RENAME => Act::Rename,
            ids::DEVICES => Act::Devices,
            ids::HISTORY => Act::History,
            ids::RECOVERY_KEY => Act::RecoveryKey,
            ids::EVENTS => Act::Events,
            ids::USE_CANCEL => Act::CloseUse(key),
            ids::USE_NOW => Act::UseNow(key),
            ids::USE_CHANGES => Act::ShowChanges(key),
            _ => return None,
        })
    }
}

impl App for AboutApp {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        view::all_windows(&self.about)
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        let about = &self.about;
        let nothing = View::new;
        if window == windows::ABOUT {
            return sheet::view(about, &self.beside, cx);
        }
        if window == windows::SOURCE {
            return about.dialog().map_or_else(nothing, view::source_view);
        }
        if window == windows::ORIGIN {
            return about
                .origin()
                .map_or_else(nothing, |d| view::origin_view(about, d));
        }
        if window == windows::CHOOSER {
            return about
                .chooser()
                .map_or_else(nothing, |chooser| ui::chooser_view(chooser, cx));
        }
        let review = AboutApp::key_of(window).and_then(|key| about.review(key));
        review.map_or_else(nothing, |review| view::use_view(review, &self.beside, cx))
    }

    fn menu(&self, _window: &str, id: &str) -> Vec<MenuItem> {
        if id != ids::VERSIONS {
            return Vec::new();
        }
        let versions = self.about.versions(&self.now).into_iter().enumerate();
        versions
            .map(|(at, version)| {
                MenuItem::new(format!("{VERSION}{at}"), version.text)
                    .enabled(version.build.is_some())
            })
            .collect()
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        self.now = cx.now().clone();
        let key = AboutApp::key_of(&event.window).unwrap_or_default();
        if let (What::Select(selection), ids::USE_LINES) = (&event.what, event.id.as_str()) {
            match selection.lead {
                Some(at) => self.beside.at.insert(key, at),
                None => self.beside.at.remove(&key),
            };
            return;
        }
        if let Some(act) = self.act_for(&event) {
            if act == Act::Versions {
                cx.open_menu(windows::ABOUT, ids::VERSIONS);
            }
            let before = self.about.chooser().is_some();
            self.about.act(act);
            // It takes the window of the question before, and that may be anywhere below the one that was clicked.
            if self.about.chooser().is_some() && !before {
                cx.raise(windows::CHOOSER);
            }
            self.carry(cx);
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::Back(Back::Answer(ticket, reply)) => self.about.answer(ticket, reply),
            Msg::Back(Back::News(news)) => self.about.news(news),
            Msg::Back(Back::Called(call)) => {
                let args = match call {
                    Call::Open(args) => args,
                    Call::Activate => Vec::new(),
                };
                match (asked_for(&args), asked_system(&args)) {
                    (Some(address), _) => {
                        self.about.open_address(address);
                        cx.raise(windows::SOURCE);
                    }
                    (None, Some(tab)) => {
                        self.about.open_at(tab);
                        cx.raise(windows::ABOUT);
                    }
                    (None, None) => {
                        self.about.open_about();
                        cx.raise(windows::ABOUT);
                    }
                }
            }
            Msg::Back(back) => self.link.heard(back, cx),
            Msg::Machine(machine) => {
                let then = machine.up.and_then(|up| cx.now().checked_sub(up).ok());
                self.beside.started = then;
                self.beside.machine = Some(*machine);
            }
            Msg::Offered(ticket, reply) => self.about.offered(ticket, reply),
        }
        self.carry(cx);
    }

    fn row_of(&self, _window: &str, list: &str, name: &str) -> Option<usize> {
        let chooser = self.about.chooser()?;
        let entries = chooser.entries();
        (list == ui::choose::LIST).then(|| entries.ready()?.iter().position(|e| e.name == name))?
    }

    fn save(&self) -> Json {
        serde_json::to_value(self.about.save()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_says_what_to_open() {
        let asked = |arg: &str| asked_for(&[arg.to_string()]);
        assert_eq!(asked("doma:sources?open="), Some(String::new()));
        assert_eq!(
            asked("doma:sources?open=https%3A%2F%2Fcodeberg.org/studio/my%20profile").as_deref(),
            Some("https://codeberg.org/studio/my profile")
        );
        assert_eq!(asked("doma:sources?open=100%").as_deref(), Some("100%"));
        assert_eq!(asked_for(&[]), None);
    }
}
