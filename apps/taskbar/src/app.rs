//! The taskbar as an app: takes what happens to the [`model`](crate::model), and what the model wants to where it is done.

use crate::controls::{CHOOSE, DOWN, MARKED, OPENS, REMOVE, SECONDARY, UNMARKED, UP};
use crate::engine::desktop;
use crate::model::apps::Icon;
use crate::model::menu::{Entry, Kind as Sort, Menu as Which};
use crate::model::tray::{DARKEST, Picture as ItemPicture, Wish};
use crate::model::windows::Row;
use crate::model::{Act, ItemUse, News, Reply, Sent, Taskbar};
use crate::pictures::{self, Pictures};
use crate::view::{Shown, place_of};
use doma_desktop::{ToCompositor, ToProgram};
use doma_toolkit::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub const APP: AppInfo = AppInfo {
    id: "taskbar",
    name: "Taskbar",
};

const BAR: &str = "taskbar";
/// The button with the main menu.
const START: &str = "taskbar.start";
const QUESTION: &str = "question";
/// The slider that shows while a key moves it.
const LEVEL: &str = "taskbar.level";
/// A popup closes by a press and would open again by the release that follows.
const SAME_CLICK: Duration = Duration::from_millis(400);

pub enum Msg {
    News(News),
    /// Icon files that were read.
    Read(Vec<(PathBuf, Option<Picture>)>),
    /// The slider has shown long enough since the key was pressed this many times.
    Shown(u32),
}

/// What is there after a restart. Whatever is missing has a default, and what a newer version added is ignored.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
struct Saved {
    /// The tray icons of other apps. Not every app announces its own a second time.
    items: Vec<String>,
}

/// Where orders go.
pub type Orders = Box<dyn FnMut(Sent)>;

/// Something below a control that is more than a menu.
struct Popup {
    menu: Which,
    /// The control it hangs on.
    anchor: String,
    /// The line that is marked, by the pointer or the keyboard. `Return` chooses this one and no other.
    hot: Option<String>,
    /// The line that got the keyboard at the start. It isn't marked before something was done.
    first: Option<String>,
}

impl Popup {
    /// How the window is called. Each has a key of its own, so that one never turns into another.
    fn key(&self) -> String {
        format!("{}.menu", self.anchor)
    }
}

/// What one notch of a wheel sends, in logical pixels.
const NOTCH: f32 = 60.0;

/// How long a slider shows after a key has moved it.
const SHOWN: Duration = Duration::from_millis(1500);

pub struct Bar {
    model: Taskbar,
    orders: Orders,
    popup: Option<Popup>,
    /// The slider that a key has moved, and how many times one has.
    level: Option<Which>,
    moved: u32,
    /// Which popup closed last, and when.
    closed: Option<(String, jiff::ZonedDateTime)>,
    /// How far the wheel has turned over a sign since the last step.
    wheel: Option<(String, f32)>,
    pictures: Pictures,
    /// The pictures that apps sent for their tray icons, ready to be drawn. By the key of the icon.
    items: HashMap<String, (ItemPicture, Arc<Picture>)>,
}

impl Bar {
    /// `begin` starts everything outside. It gets the tray icons of the last time and a way to send news.
    pub fn new(
        start: &Start,
        cx: &mut Cx<Msg>,
        begin: impl FnOnce(Vec<String>, &mut Cx<Msg>) -> Orders,
    ) -> Bar {
        let saved: Saved = start.saved_as();
        cx.desktop(desktop::watch());
        Bar {
            model: Taskbar::new(cx.now().clone()),
            orders: begin(saved.items, cx),
            popup: None,
            level: None,
            moved: 0,
            closed: None,
            wheel: None,
            pictures: Pictures::default(),
            items: HashMap::new(),
        }
    }

    pub fn model(&self) -> &Taskbar {
        &self.model
    }

    fn hear(&mut self, news: News, cx: &mut Cx<Msg>) {
        let items = matches!(news, News::Items(_));
        let called = news == News::Called;
        let key = match news {
            News::Key(key) => Some(key),
            _ => None,
        };
        let sent = self.model.hear(news);
        if let Some(menu) = key.and_then(|key| self.model.slider_of(key)) {
            self.show_level(menu, cx);
        }
        if called && self.model.is_by_key() {
            cx.focus(BAR, "taskbar.start");
        }
        self.send(sent, cx);
        if items {
            self.take_pictures();
        }
        self.read_pictures(cx);
        // The list in it may have become empty.
        if self
            .popup
            .as_ref()
            .is_some_and(|popup| popup.menu == Which::Missed && self.model.missed().is_none())
        {
            self.close_popup(cx);
        }
    }

    /// Shows a slider for a moment, without taking the keyboard from anybody. Not beside the menu that has the same one.
    fn show_level(&mut self, menu: Which, cx: &mut Cx<Msg>) {
        if self.popup.is_some() {
            return;
        }
        self.level = Some(menu);
        self.moved = self.moved.wrapping_add(1);
        cx.after(SHOWN, Msg::Shown(self.moved));
    }

    fn act(&mut self, act: Act, cx: &mut Cx<Msg>) {
        let sent = self.model.act(act);
        self.send(sent, cx);
    }

    fn send(&mut self, sent: Vec<Sent>, cx: &mut Cx<Msg>) {
        for sent in sent {
            match desktop::line(&sent.order) {
                Some(line) => {
                    cx.desktop(line);
                    let done = self.model.hear(News::Answer(sent.ticket, Ok(Reply::Done)));
                    debug_assert!(done.is_empty(), "windows lead to nothing else");
                }
                None => (self.orders)(sent),
            }
        }
    }

    /// Prepares the pictures that apps sent, once for each.
    fn take_pictures(&mut self) {
        let mut before = std::mem::take(&mut self.items);
        for (_, item) in self.model.items() {
            let ItemPicture::Pixels(pixels) = &item.picture else {
                continue;
            };
            let ready = match before.remove(&item.key) {
                Some((from, ready)) if from == item.picture => ready,
                _ => Arc::new(pictures::from_rgba(
                    pixels.width,
                    pixels.height,
                    &pixels.rgba,
                )),
            };
            self.items
                .insert(item.key.clone(), (item.picture.clone(), ready));
        }
    }

    /// Reads the icon files of everything that shows, beside the interface.
    fn read_pictures(&mut self, cx: &mut Cx<Msg>) {
        let file = |icon: &Icon| match icon {
            Icon::File(path) => Some(path.clone()),
            Icon::Look(_) => None,
        };
        let mut wanted: Vec<PathBuf> = Vec::new();
        for row in self.model.rows() {
            match row {
                Row::App { icon, .. } => wanted.extend(file(&icon)),
                Row::Window(window) => wanted.extend(window.icon.as_ref().and_then(file)),
            }
        }
        for (_, item) in self.model.items() {
            if let ItemPicture::Icon(icon) = &item.picture {
                wanted.extend(file(icon));
            }
        }
        if self
            .popup
            .as_ref()
            .is_some_and(|popup| popup.menu == Which::Missed)
        {
            let entries = self.model.menu(&Which::Missed);
            wanted.extend(
                entries
                    .iter()
                    .filter_map(|entry| file(entry.icon.as_ref()?)),
            );
        }
        // Those in the menu as well, so that it opens complete.
        let entries = self.model.menu(&Which::Doma);
        let nested = entries.iter().flat_map(|entry| &entry.children);
        wanted.extend(
            entries
                .iter()
                .chain(nested)
                .filter_map(|entry| file(entry.icon.as_ref()?)),
        );
        let missing = self.pictures.missing(&wanted);
        if !missing.is_empty() {
            self.pictures.begun(&missing);
            cx.work(move || Msg::Read(pictures::read_all(missing)));
        }
    }

    fn toggle_popup(&mut self, anchor: &str, menu: Which, cx: &mut Cx<Msg>) {
        let was_open = self
            .popup
            .as_ref()
            .is_some_and(|popup| popup.anchor == anchor);
        self.close_popup(cx);
        let just_closed = self.closed.take().is_some_and(|(other, when)| {
            let since = cx.now().duration_since(&when);
            other == anchor && since.unsigned_abs() < SAME_CLICK
        });
        if was_open || just_closed {
            return;
        }
        self.level = None;
        let sent = self.model.opened(&menu);
        self.send(sent, cx);
        self.popup = Some(Popup {
            menu,
            anchor: anchor.to_owned(),
            hot: None,
            first: None,
        });
        // Not where it was the last time.
        self.focus_first(cx);
        self.read_pictures(cx);
    }

    fn close_popup(&mut self, cx: &mut Cx<Msg>) {
        if let Some(popup) = self.popup.take() {
            let sent = self.model.closed(&popup.menu);
            self.send(sent, cx);
        }
    }

    /// The volume, or the first line that can be chosen, gets the keyboard.
    fn focus_first(&mut self, cx: &mut Cx<Msg>) {
        let Some(popup) = &self.popup else { return };
        let entries = self.model.menu(&popup.menu);
        let slider = |entry: &&Entry| matches!(entry.kind, Sort::Slider(..));
        let first = entries.iter().find(slider).map(|entry| entry.id.clone());
        let first = first.or_else(|| self.lines().into_iter().next());
        let Some(popup) = &mut self.popup else { return };
        if let Some(id) = &first {
            cx.focus(popup.key(), id.as_str());
        }
        popup.first = first;
    }

    /// The lines of the popup that can be chosen.
    fn lines(&self) -> Vec<String> {
        let Some(popup) = &self.popup else {
            return Vec::new();
        };
        let entries = self.model.menu(&popup.menu).into_iter();
        entries
            .filter(|entry| entry.act.is_some() && entry.enabled)
            .map(|entry| entry.id)
            .collect()
    }

    /// Marks the next line, or the one before.
    fn step(&mut self, down: bool, cx: &mut Cx<Msg>) {
        let lines = self.lines();
        let count = lines.len();
        let Some(popup) = self.popup.as_mut().filter(|_| count > 0) else {
            return;
        };
        let hot = popup.hot.as_ref();
        let at = hot.and_then(|hot| lines.iter().position(|line| line == hot));
        let next = match (at, down) {
            (None, true) => 0,
            (None, false) => count - 1,
            (Some(at), true) => (at + 1) % count,
            (Some(at), false) => (at + count - 1) % count,
        };
        popup.hot = Some(lines[next].clone());
        popup.first = None;
        cx.focus(popup.key(), lines[next].as_str());
    }

    fn slide(&mut self, id: &str, level: f64, cx: &mut Cx<Msg>) {
        let level = level.round().clamp(0.0, 100.0) as u8;
        let wish = match id {
            "tray.brightness.level" => Wish::Brightness(level.max(DARKEST)),
            _ => Wish::Volume(level),
        };
        self.act(Act::Wish(wish), cx);
    }

    /// Something happened in the open popup.
    fn popup_event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let Some(popup) = &mut self.popup else {
            return;
        };
        match event.what {
            What::Close => {
                self.closed = Some((popup.anchor.clone(), cx.now().clone()));
                self.close_popup(cx);
            }
            What::Cancel => self.close_popup(cx),
            What::Hover(true) => {
                cx.focus(popup.key(), event.id.as_str());
                popup.hot = Some(event.id);
                popup.first = None;
            }
            What::Hover(false) if popup.hot.as_ref() == Some(&event.id) => {
                popup.hot = None;
                if matches!(popup.menu, Which::Volume | Which::Night) {
                    // The arrow keys go on changing it.
                    self.focus_first(cx);
                }
            }
            What::Change(Value::Number(level)) => self.slide(&event.id, level, cx),
            What::Activate => self.choose_in_popup(&event.id, cx),
            What::Custom(what) => match what.as_str() {
                Some(MARKED) if popup.first.as_ref() != Some(&event.id) => {
                    popup.hot = Some(event.id);
                    popup.first = None;
                }
                Some(UNMARKED) => {
                    popup.first = None;
                    popup.hot.take_if(|hot| *hot == event.id);
                }
                Some(UP) => self.step(false, cx),
                Some(DOWN) => self.step(true, cx),
                // Nobody chooses what isn't marked, so the first press only marks it.
                Some(CHOOSE) if popup.hot.as_ref() != Some(&event.id) => {
                    popup.hot = Some(event.id);
                }
                Some(CHOOSE) => self.choose_in_popup(&event.id, cx),
                Some(REMOVE) => self.choose_in_popup(&format!("{}.close", event.id), cx),
                _ => {}
            },
            What::Key(press) if press.mods.is_none() => match press.key {
                Key::Down => self.step(true, cx),
                Key::Up => self.step(false, cx),
                _ => {}
            },
            _ => {}
        }
    }

    fn choose_in_popup(&mut self, id: &str, cx: &mut Cx<Msg>) {
        let Some(popup) = &self.popup else { return };
        let menu = popup.menu.clone();
        let entries = self.model.menu(&menu);
        let act = Entry::find(&entries, id).and_then(|entry| entry.act.as_ref());
        // Whoever reads one or takes it off the list goes on with the others.
        let stays = matches!(act, Some(Act::ReadMissed(_) | Act::ForgetMissed(_)));
        let before = self.lines();
        let sent = self.model.choose(&menu, id);
        self.send(sent, cx);
        if !stays || self.model.missed().is_none() {
            self.close_popup(cx);
            self.model.let_go();
            return;
        }
        // The mark goes to the line after one that is gone.
        let lines = self.lines();
        if let Some(gone) = before.iter().position(|line| !lines.contains(line))
            && let Some(line) = lines.get(gone.min(lines.len().saturating_sub(1)))
            && let Some(popup) = &mut self.popup
        {
            cx.focus(popup.key(), line.as_str());
            popup.hot = Some(line.clone());
        }
    }

    /// How many notches the wheel has turned over this sign. Two fingers on a touchpad send many small parts of one.
    fn notches(&mut self, id: &str, dy: f32) -> u32 {
        let before = self.wheel.take();
        let same = before.filter(|(over, far)| over == id && far * dy > 0.0);
        let far = same.map_or(0.0, |(_, far)| far) + dy;
        self.wheel = Some((id.to_owned(), far % NOTCH));
        (far / NOTCH).abs() as u32
    }

    /// Something happened to a part of the bar, or in one of its menus.
    fn bar_event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let id = event.id.as_str();
        // A line of a menu. The control it belongs to is the target.
        if !event.target.is_empty() {
            if event.what == What::Activate
                && let Some(menu) = self.model.menu_of(&event.target)
            {
                let sent = self.model.choose(&menu, id);
                self.send(sent, cx);
                self.model.let_go();
            }
            return;
        }
        match event.what {
            What::Cancel => self.model.let_go(),
            // Typing in the main menu means searching. What is typed until Search shows waits for it.
            What::Key(press) if id == START => {
                if let Key::Char(letter) = press.key {
                    cx.desktop(ToCompositor::HoldKeys);
                    self.act(Act::Search(letter.to_string()), cx);
                    self.model.let_go();
                }
            }
            What::Activate => match id {
                "taskbar.clock" => self.toggle_popup(id, Which::Clock, cx),
                "tray.volume" => self.toggle_popup(id, Which::Volume, cx),
                "tray.night-light" => self.toggle_popup(id, Which::Night, cx),
                "taskbar.missed" => self.toggle_popup(id, Which::Missed, cx),
                "taskbar.changes" => {
                    self.act(Act::Changes, cx);
                    self.model.let_go();
                }
                _ => {
                    match self.model.menu_of(id) {
                        Some(Which::Window(window)) => self.act(Act::Line(window), cx),
                        Some(Which::Item(key)) => {
                            self.act(Act::Item(key, ItemUse::Activate), cx);
                        }
                        _ => {}
                    }
                    self.model.let_go();
                }
            },
            What::Scroll { dy, .. } if dy != 0.0 => {
                if id == "tray.volume" || id == "tray.night-light" {
                    let up = dy < 0.0;
                    for _ in 0..self.notches(id, dy) {
                        let system = self.model.system();
                        let wish = match (id, system.sound, system.brightness) {
                            ("tray.volume", Some(sound), _) => Wish::Volume(sound.beside(up)),
                            ("tray.night-light", _, Some(now)) => {
                                let next = if up { now + 5 } else { now.saturating_sub(5) };
                                Wish::Brightness(next.clamp(DARKEST, 100))
                            }
                            _ => break,
                        };
                        self.act(Act::Wish(wish), cx);
                    }
                } else if let Some(Which::Item(key)) = self.model.menu_of(id) {
                    let by = dy.round().clamp(-1000.0, 1000.0) as i32;
                    self.act(Act::Item(key, ItemUse::Scroll(by)), cx);
                }
            }
            What::Custom(what) => match (self.model.menu_of(id), what.as_str()) {
                (Some(menu), Some(OPENS)) => {
                    // One at a time.
                    self.close_popup(cx);
                    let sent = self.model.opened(&menu);
                    self.send(sent, cx);
                }
                (Some(Which::Item(key)), Some(SECONDARY)) => {
                    self.act(Act::Item(key, ItemUse::Secondary), cx);
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn shown(&self) -> HashMap<String, Arc<Picture>> {
        self.items
            .iter()
            .map(|(key, (_, ready))| (key.clone(), ready.clone()))
            .collect()
    }
}

impl App for Bar {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        let look = Look::built_in();
        let bar = doma_toolkit::Bar {
            name: "taskbar".into(),
            // A window that fills the display covers the taskbar, but never the sign that somebody is watching.
            layer: match self.model.sharing() {
                Some(_) => Layer::Overlay,
                None => Layer::Top,
            },
            sides: [true, true, false, false],
            // On demand, only a click gives it the keyboard. A question has a window of its own, which needs it.
            keyboard: if self.model.is_by_key() && self.model.question().is_none() {
                BarKeyboard::Exclusive
            } else {
                BarKeyboard::OnDemand
            },
            ..doma_toolkit::Bar::default()
        };
        let mut windows = vec![WindowSpec::bar(
            BAR,
            bar,
            Extent::FitHeight(look.size.deskbar.width),
        )];
        if let Some(popup) = &self.popup {
            let anchor = match popup.menu {
                Which::Clock | Which::Volume | Which::Night => place_of(&popup.anchor),
                _ => popup.anchor.clone(),
            };
            windows.push(WindowSpec::popup(popup.key(), BAR, anchor, Extent::Fit));
        }
        if self.level.is_some() {
            let bar = doma_toolkit::Bar {
                name: LEVEL.into(),
                // A film that fills the display is where the keys are used most.
                layer: Layer::Overlay,
                // In the middle, where it covers nothing of the taskbar.
                sides: [false, false, true, false],
                margins: [0.0, 0.0, look.size.deskbar.level[1], 0.0].map(Into::into),
                ..doma_toolkit::Bar::default()
            };
            windows.push(WindowSpec::bar(LEVEL, bar, Extent::Fit));
        }
        if let Some(question) = self.model.question() {
            windows.push(WindowSpec::alert(QUESTION, question.title, BAR));
        }
        windows
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        let items = self.shown();
        let shown = Shown {
            model: &self.model,
            pictures: &self.pictures,
            items: &items,
            open: self.popup.as_ref().map(|popup| popup.anchor.as_str()),
            hot: self.popup.as_ref().and_then(|popup| popup.hot.as_deref()),
        };
        match (window, &self.popup, self.model.question()) {
            (BAR, ..) => shown.bar(cx),
            (QUESTION, _, Some(question)) => shown.question(&question, cx),
            (LEVEL, ..) => {
                let entries = self.level.iter().flat_map(|menu| self.model.menu(menu));
                shown.level(entries, cx)
            }
            (_, Some(popup), _) => shown.popup(&self.model.menu(&popup.menu), cx),
            _ => View::new(),
        }
    }

    fn menu(&self, _window: &str, id: &str) -> Vec<MenuItem> {
        let Some(menu) = self.model.menu_of(id) else {
            return Vec::new();
        };
        items(&self.model.menu(&menu), &self.pictures)
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        match event.window.as_str() {
            BAR => self.bar_event(event, cx),
            QUESTION => {
                let question = self.model.question();
                let act = match event.what {
                    What::Activate => question
                        .and_then(|q| q.buttons.into_iter().find(|b| b.id == event.id))
                        .map(|button| button.act),
                    What::Close => Some(Act::Dismiss),
                    _ => None,
                };
                if let Some(act) = act {
                    self.act(act, cx);
                }
            }
            LEVEL => {
                if let (What::Change(Value::Number(level)), Some(menu)) =
                    (&event.what, self.level.clone())
                {
                    self.slide(&event.id, *level, cx);
                    self.show_level(menu, cx);
                }
            }
            _ => self.popup_event(event, cx),
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::News(news) => self.hear(news, cx),
            Msg::Read(read) => self.pictures.learn(read),
            Msg::Shown(moved) if moved == self.moved => self.level = None,
            Msg::Shown(_) => {}
        }
    }

    fn desktop(&mut self, line: &ToProgram, cx: &mut Cx<Msg>) {
        if *line == ToProgram::Super {
            // The compositor has just given the bar the keyboard for this.
            self.close_popup(cx);
            let sent = self.model.opened(&Which::Doma);
            self.send(sent, cx);
            cx.open_menu(BAR, START);
        }
        if let Some(news) = desktop::news(line) {
            self.hear(news, cx);
        }
    }

    fn save(&self) -> serde_json::Value {
        let saved = Saved {
            items: self.model.item_keys(),
        };
        serde_json::to_value(saved).unwrap_or_default()
    }
}

/// Lines of the model as a menu of the toolkit.
fn items(entries: &[Entry], pictures: &Pictures) -> Vec<MenuItem> {
    entries
        .iter()
        .map(|entry| {
            let item = match entry.kind {
                Sort::Separator => return MenuItem::line(),
                Sort::Heading => return MenuItem::heading(entry.text.as_str()),
                Sort::Note => MenuItem::new("", entry.text.as_str()).disabled(true),
                Sort::Check(on) | Sort::Radio(on) => {
                    MenuItem::new(entry.id.as_str(), entry.text.as_str()).checked(on)
                }
                _ => MenuItem::new(entry.id.as_str(), entry.text.as_str()),
            };
            let item = match &entry.icon {
                Some(Icon::Look(name)) => item.icon(name.as_str()),
                Some(Icon::File(path)) => match pictures.get(path) {
                    Some(picture) => item.picture(picture),
                    None => item.icon("app"),
                },
                None => item,
            };
            let mut item = item.enabled(entry.enabled);
            item.children = items(&entry.children, pictures);
            item
        })
        .collect()
}
