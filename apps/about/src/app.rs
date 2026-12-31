//! System Properties as an app: windows, and what a click means to the model.

use crate::link::{Back, Link};
use crate::model::{About, Act, Key as Which, Saved, Tab};
use crate::sheet;
use crate::single::Call;
use crate::view::{self, Beside, ids, windows};
use doma_hardware::Machine;
use doma_toolkit::*;
use serde_json::Value as Json;

pub const APP: AppInfo = AppInfo {
    id: "about",
    name: "System Properties",
};

/// The address other programs open this app with: `doma:sources?open=https://…`.
const ADDRESS: &str = "doma:sources";

/// And this one names one of the tabs: `doma:system/hardware`.
const SYSTEM: &str = "doma:system";

/// Profiles and older programs can still name the former Updates tab.
fn asked_updates(args: &[String]) -> bool {
    args.iter()
        .any(|arg| arg.trim_end_matches('/') == "doma:system/updates")
}
// There is one at a time, and it is moved twice.
#[allow(clippy::large_enum_variant)]
pub enum Msg {
    Back(Back),
    Machine(Box<Machine>),
}

pub struct AboutApp {
    about: About,
    link: Link<Msg>,
    beside: Beside,
    /// The question for an address is open.
    asking: bool,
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
        AboutApp::with(link, Machine::look, start, cx)
    }

    pub fn with(
        link: Link<Msg>,
        look: fn() -> Machine,
        start: Start,
        cx: &mut Cx<Msg>,
    ) -> AboutApp {
        let saved: Option<Saved> = start.saved.is_some().then(|| start.saved_as());
        let mut app = AboutApp {
            about: About::new(saved, asked_for(&start.args)),
            link,
            beside: Beside::default(),
            asking: false,
            look,
            has_looked: false,
        };
        if asked_updates(&start.args) {
            app.about.act(Act::CloseAbout);
            app.about.act(Act::Updates);
        } else if let Some(tab) = asked_system(&start.args) {
            app.about.open_at(tab);
        }
        app.carry(cx);
        app
    }

    /// Does what the model left to do.
    fn carry(&mut self, cx: &mut Cx<Msg>) {
        self.link.send(self.about.take_asks(), cx);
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
        let asking = self.about.dialog().is_some();
        if asking && !self.asking {
            cx.focus(windows::SOURCE, ids::ADDRESS);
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
            What::Change(Value::Choice(at)) if id == ids::TABS => {
                return Some(Act::Show(*Tab::ALL.get(*at)?));
            }
            What::Close => {
                return Some(if window == windows::SOURCE {
                    Act::CloseSource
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
        Some(match id {
            ids::TRY_AGAIN => Act::TryAgain,
            ids::CANCEL => Act::CloseSource,
            ids::GO => Act::Go,
            ids::CLOSE => Act::CloseAbout,
            ids::NEW_VERSION => Act::Updates,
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

    // An old Updates shortcut opens no window here. Wait for the session to accept the handoff.
    fn stays_without_windows(&self) -> bool {
        !self.about.is_over()
    }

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
        let review = AboutApp::key_of(window).and_then(|key| about.review(key));
        review.map_or_else(nothing, |review| view::use_view(review, &self.beside, cx))
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let key = AboutApp::key_of(&event.window).unwrap_or_default();
        if let (What::Select(selection), ids::USE_LINES) = (&event.what, event.id.as_str()) {
            match selection.lead {
                Some(at) => self.beside.at.insert(key, at),
                None => self.beside.at.remove(&key),
            };
            return;
        }
        if let Some(act) = self.act_for(&event) {
            self.about.act(act);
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
                if asked_updates(&args) {
                    self.about.act(Act::Updates);
                    self.carry(cx);
                    return;
                }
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
        }
        self.carry(cx);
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
