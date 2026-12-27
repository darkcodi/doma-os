//! System Properties as an app: windows, and what a click means to the model.

use crate::model::{
    About, Act, Build, Effect, Key as Which, PreviewState, Saved, Source, Tab, Topic,
};
use crate::offers::{self, Offers};
use crate::picture::{self, Pixels};
use crate::screen::Told;
use crate::sheet;
use crate::view::{self, Beside, ids, windows};
use crate::viewer::Viewer;
use doma_desktop::ToCompositor;
use doma_hardware::Machine;
use doma_profile::from_doma;
use doma_share::ask::Ticket;
use doma_share::link::{Back, Link};
use doma_share::single::Call;
use doma_share::ui;
use doma_toolkit::*;
use serde_json::Value as Json;
use std::path::{Path, PathBuf};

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
    /// And whether there is a Device Manager.
    Machine(Box<Machine>, bool),
    Picture(Which, Option<Pixels>),
    Offered(Ticket, offers::Reply),
    Screen(Which, Told),
}

pub struct AboutApp {
    about: About,
    link: Link<Msg>,
    offers: Offers,
    beside: Beside,
    /// Previews whose frame the compositor knows about.
    framed: Vec<Which>,
    /// The question for an address is open.
    asking: bool,
    /// When somebody last did something, for the menu of versions.
    now: jiff::ZonedDateTime,
    /// Says what this computer is, and whether there is a Device Manager. Asked once each time a window opens that shows it.
    look: fn() -> (Machine, bool),
    has_looked: bool,
    /// Decodes pictures of other people, in a process of its own. It is this program.
    pub decoder: PathBuf,
}

/// The tab of System Properties that is asked for.
fn asked_system(args: &[String]) -> Option<Tab> {
    let rest = args.iter().find_map(|arg| arg.strip_prefix(SYSTEM))?;
    Some(Tab::named(rest.trim_matches('/')).unwrap_or_default())
}

/// What this computer is, and whether there is a Device Manager. It reads files, so it runs beside the interface.
pub fn look_at_the_machine() -> (Machine, bool) {
    let build = doma_beside::build();
    let has_devices = build.is_some_and(|build| build.join("bin/doma-devices").exists());
    (Machine::look(), has_devices)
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
        AboutApp::with(link, Offers::on_the_bus(), look_at_the_machine, start, cx)
    }

    pub fn with(
        link: Link<Msg>,
        offers: Offers,
        look: fn() -> (Machine, bool),
        start: Start,
        cx: &mut Cx<Msg>,
    ) -> AboutApp {
        let saved: Option<Saved> = start.saved.is_some().then(|| start.saved_as());
        let mut app = AboutApp {
            about: About::new(saved, asked_for(&start.args)),
            link,
            offers,
            beside: Beside::default(),
            framed: Vec::new(),
            asking: false,
            now: cx.now().clone(),
            look,
            has_looked: false,
            decoder: std::env::current_exe().unwrap_or_default(),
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
                Effect::Picture(key, path) => {
                    let decoder = self.decoder.clone();
                    cx.work(move || {
                        // Twice the size it is shown in, for displays with small pixels.
                        let picture = match from_doma(&path) {
                            Some(name) => picture::of_doma(name, 640, 400),
                            None => picture::decode(&decoder, Path::new(&path), 640, 400),
                        };
                        if let Err(why) = &picture {
                            tracing::warn!(
                                "The wallpaper of an opened profile can't be shown: {why}"
                            );
                        }
                        Msg::Picture(key, picture.ok())
                    })
                }
                Effect::Ask(ticket, ask) => {
                    let offers = self.offers.clone();
                    cx.spawn(async move { Msg::Offered(ticket, offers.answer(ask).await) });
                }
            }
        }
        let shows_it = self.about.is_about_open();
        if shows_it && !self.has_looked {
            let look = self.look;
            cx.work(move || {
                let (machine, has_devices) = look();
                Msg::Machine(Box::new(machine), has_devices)
            });
        }
        self.has_looked = shows_it;
        self.look_after_previews(cx);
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

    /// Joins windows with the displays behind them, and forgets the ones that are gone.
    fn look_after_previews(&mut self, cx: &mut Cx<Msg>) {
        let about = &self.about;
        let running = |key: Which| {
            let preview = about.desktop(key)?.preview.as_ref()?;
            match &preview.state {
                PreviewState::Running(running) => running.display.clone(),
                _ => None,
            }
        };
        self.beside.viewers.retain(|key, _| running(*key).is_some());
        self.beside
            .pictures
            .retain(|key, _| about.desktop(*key).is_some());
        self.beside
            .at
            .retain(|(key, _), _| about.desktop(*key).is_some());
        self.framed
            .retain(|key| about.desktop(*key).is_some_and(|d| d.preview.is_some()));
        for desktop in about.desktops() {
            let key = desktop.key;
            if desktop.preview.is_some() && !self.framed.contains(&key) {
                self.framed.push(key);
                cx.desktop(ToCompositor::Frame {
                    window: Some(format!("{}{key}", windows::PREVIEW)),
                    pid: None,
                    style: "preview".into(),
                    label: Some("Preview".into()),
                });
            }
            if let Some(socket) = running(key)
                && !self.beside.viewers.contains_key(&key)
            {
                let viewer = Viewer::start(socket.into(), cx, move |told| Msg::Screen(key, told));
                self.beside.viewers.insert(key, viewer);
            }
        }
    }

    /// The window a key belongs to: `review-3` is about desktop 3.
    fn key_of(window: &str) -> Option<Which> {
        window.rsplit_once('-')?.1.parse().ok()
    }

    fn act_for(&self, event: &Event) -> Option<Act> {
        let id = event.id.as_str();
        let window = event.window.as_str();
        let key = AboutApp::key_of(window).unwrap_or_default();
        if window == windows::QUESTION {
            let question = self.about.question()?;
            if let Topic::Choosing(chooser) = &question.topic {
                return ui::chooser_event(chooser, id, &event.what).map(Act::Chooser);
            }
            if matches!(event.what, What::Close) {
                return Some(Act::CloseQuestion);
            }
            if !matches!(event.what, What::Activate | What::Change(Value::Bool(_))) {
                return None;
            }
            if let Some(path) = id.strip_prefix(ids::TAKE) {
                let Topic::Files { list, .. } = &question.topic else {
                    return None;
                };
                let (_, take) = list.ready()?.iter().find(|(f, _)| f.path == path)?;
                return Some(Act::Take(path.into(), !take));
            }
            let name = id.strip_prefix(ids::ALERT)?;
            let buttons = self.about.words(question).buttons;
            return Some(Act::Answer(buttons.iter().position(|b| b.id == name)?));
        }
        match &event.what {
            // A radio button tells only that it is on now.
            What::Activate | What::Change(Value::Bool(_)) => {}
            What::Change(Value::Text(text)) if id == ids::ADDRESS => {
                return Some(Act::Address(text.clone()));
            }
            What::Submit if id == ids::ADDRESS => return Some(Act::Go),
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
            // One window is about one profile, so the first one counts.
            What::Drop(dropped) if matches!(id, ids::ABOUT_WINDOW | ids::SOURCE_WINDOW) => {
                let path = dropped.files().into_iter().next()?;
                let path = path.to_str()?;
                return Some(Act::Drop(doma_share::service::shorten(path)));
            }
            What::Close => {
                return Some(if window == windows::SOURCE {
                    Act::CloseSource
                } else if window == windows::ORIGIN {
                    Act::CloseOrigin
                } else if window.starts_with(windows::REVIEW) {
                    Act::CloseReview(key)
                } else if window.starts_with(windows::PREVIEW) {
                    Act::ClosePreview(key)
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
        if let Some(name) = id.strip_prefix(ids::USE_COMPUTER) {
            let using = self.about.desktop(key)?.using.as_ref()?;
            return Some(Act::UseOn(key, name.into(), !using.chosen.contains(name)));
        }
        Some(match id {
            ids::CHANGE_BUILD => Act::ChangeBuild,
            ids::OPEN => Act::ChangeProfile,
            ids::SHARE => Act::Share,
            ids::ACTIVATE => Act::Activate,
            ids::TRY_AGAIN => Act::TryAgain,
            ids::BROWSE | ids::FOLDER_BROWSE => Act::Browse,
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
            ids::THEIRS => Act::RunOn(key, Build::Theirs),
            ids::MINE => Act::RunOn(key, Build::Mine),
            ids::SAVE_AS | ids::PREVIEW_SAVE_AS => Act::SaveAs(key),
            ids::USE | ids::PREVIEW_USE => Act::Use(key),
            ids::TRY => Act::Try(key),
            ids::USE_CANCEL => Act::CloseUse(key),
            ids::USE_NOW => Act::UseNow(key),
            ids::USE_CHANGES => Act::ShowChanges(key),
            ids::PREVIEW_CLOSE => Act::ClosePreview(key),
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
        if window == windows::QUESTION {
            return about
                .question()
                .map_or_else(nothing, |q| view::question_view(about, q, cx));
        }
        let Some(desktop) = AboutApp::key_of(window).and_then(|key| about.desktop(key)) else {
            return nothing();
        };
        match (&desktop.preview, &desktop.using) {
            (Some(preview), _) if window.starts_with(windows::PREVIEW) => {
                view::preview_view(desktop, preview, &self.beside, cx)
            }
            (_, Some(using)) if window.starts_with(windows::USE) => {
                view::use_view(desktop, using, about.computer(), &self.beside, cx)
            }
            _ => view::review_view(about, desktop, &self.beside, cx),
        }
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
        match (&event.what, event.id.as_str()) {
            (What::Select(selection), list @ (ids::LINES | ids::USE_LINES)) => {
                let list = (key, list == ids::USE_LINES);
                match selection.lead {
                    Some(at) => self.beside.at.insert(list, at),
                    None => self.beside.at.remove(&list),
                };
                return;
            }
            (What::Custom(did), ids::PREVIEW_SCREEN) => {
                if let Some(viewer) = self.beside.viewers.get_mut(&key)
                    && viewer.did(did)
                {
                    cx.paste(event.window.as_str(), ids::PREVIEW_SCREEN);
                }
                return;
            }
            (What::Paste(text), ids::PREVIEW_SCREEN) => {
                if let Some(viewer) = self.beside.viewers.get_mut(&key) {
                    viewer.copied_outside(text);
                }
                return;
            }
            // Whatever is held must not stay down inside.
            (What::Active(false), _) => {
                if let Some(viewer) = self.beside.viewers.get_mut(&key) {
                    viewer.leave();
                }
                return;
            }
            _ => {}
        }
        if let Some(act) = self.act_for(&event) {
            if act == Act::Versions {
                cx.open_menu(windows::ABOUT, ids::VERSIONS);
            }
            let question = |about: &About| {
                let question = about.question()?;
                Some((question.key, std::mem::discriminant(&question.topic)))
            };
            let before = question(&self.about);
            self.about.act(act);
            let now = question(&self.about);
            // It takes the window of the question before, and that may be anywhere below the one that was clicked.
            if now.is_some() && now != before {
                cx.raise(windows::QUESTION);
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
            Msg::Machine(machine, has_devices) => {
                let then = machine.up.and_then(|up| cx.now().checked_sub(up).ok());
                self.beside.started = then;
                self.beside.machine = Some(*machine);
                self.beside.has_devices = has_devices;
            }
            Msg::Picture(key, pixels) => {
                self.about.act(Act::Pictured(key, pixels.is_some()));
                if let Some(pixels) = pixels {
                    self.beside.pictures.insert(key, view::to_picture(&pixels));
                }
            }
            Msg::Offered(ticket, reply) => self.about.offered(ticket, reply),
            Msg::Screen(key, told) => {
                if let Some(viewer) = self.beside.viewers.get_mut(&key)
                    && let Some(text) = viewer.told(told)
                {
                    cx.copy(text);
                }
                return;
            }
        }
        self.carry(cx);
    }

    fn row_of(&self, _window: &str, list: &str, name: &str) -> Option<usize> {
        let Topic::Choosing(chooser) = &self.about.question()?.topic else {
            return None;
        };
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
            asked("doma:sources?open=https%3A%2F%2Fcodeberg.org/mira/my%20desktop").as_deref(),
            Some("https://codeberg.org/mira/my desktop")
        );
        assert_eq!(asked("doma:sources?open=100%").as_deref(), Some("100%"));
        assert_eq!(asked_for(&[]), None);
    }
}
