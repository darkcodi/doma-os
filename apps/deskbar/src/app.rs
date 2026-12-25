//! The Deskbar as an app: takes what happens to the [`model`](crate::model), and what the model wants to where it is done.

use crate::controls::{OPENS, SECONDARY};
use crate::engine::desktop;
use crate::model::apps::Icon;
use crate::model::menu::{Entry, Kind as Sort, Menu as Which};
use crate::model::tray::{Picture as ItemPicture, Wish};
use crate::model::windows::Row;
use crate::model::{Act, Deskbar, ItemUse, News, Reply, Sent};
use crate::pictures::{self, Pictures};
use crate::view::Shown;
use doma_desktop::ToProgram;
use doma_toolkit::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub const APP: AppInfo = AppInfo {
    id: "deskbar",
    name: "Deskbar",
};

const BAR: &str = "deskbar";
const QUESTION: &str = "question";
/// A popup closes by a press and would open again by the release that follows.
const SAME_CLICK: Duration = Duration::from_millis(400);

pub enum Msg {
    News(News),
    /// Icon files that were read.
    Read(Vec<(PathBuf, Option<Picture>)>),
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
    hot: Option<String>,
}

pub struct Bar {
    model: Deskbar,
    orders: Orders,
    popup: Option<Popup>,
    /// Which popup closed last, and when.
    closed: Option<(String, jiff::ZonedDateTime)>,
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
            model: Deskbar::new(cx.now().clone()),
            orders: begin(saved.items, cx),
            popup: None,
            closed: None,
            pictures: Pictures::default(),
            items: HashMap::new(),
        }
    }

    pub fn model(&self) -> &Deskbar {
        &self.model
    }

    fn hear(&mut self, news: News, cx: &mut Cx<Msg>) {
        let items = matches!(news, News::Items(_));
        let sent = self.model.hear(news);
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
        let sent = self.model.opened(&menu);
        self.send(sent, cx);
        self.popup = Some(Popup {
            menu,
            anchor: anchor.to_owned(),
            hot: None,
        });
        self.read_pictures(cx);
    }

    fn close_popup(&mut self, cx: &mut Cx<Msg>) {
        if let Some(popup) = self.popup.take() {
            let sent = self.model.closed(&popup.menu);
            self.send(sent, cx);
        }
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
            What::Hover(true) => popup.hot = Some(event.id),
            What::Hover(false) if popup.hot.as_ref() == Some(&event.id) => popup.hot = None,
            What::Change(Value::Number(volume)) => {
                let volume = volume.round().clamp(0.0, 100.0) as u8;
                self.act(Act::Wish(Wish::Volume(volume)), cx);
            }
            What::Activate => self.choose_in_popup(&event.id, cx),
            What::Key(press) if press.mods.is_none() => {
                let entries = self.model.menu(&popup.menu);
                let lines: Vec<&str> = entries
                    .iter()
                    .filter(|entry| entry.act.is_some() && entry.enabled)
                    .map(|entry| entry.id.as_str())
                    .collect();
                let at = popup
                    .hot
                    .as_ref()
                    .and_then(|hot| lines.iter().position(|line| line == hot));
                let count = lines.len();
                let next = match press.key {
                    Key::Down if count > 0 => at.map_or(0, |at| (at + 1) % count),
                    Key::Up if count > 0 => at.map_or(count - 1, |at| (at + count - 1) % count),
                    Key::Return | Key::Char(' ') => {
                        if let Some(at) = at {
                            let id = lines[at].to_owned();
                            self.choose_in_popup(&id, cx);
                        }
                        return;
                    }
                    _ => return,
                };
                popup.hot = Some(lines[next].to_owned());
            }
            _ => {}
        }
    }

    fn choose_in_popup(&mut self, id: &str, cx: &mut Cx<Msg>) {
        let Some(popup) = &self.popup else { return };
        let menu = popup.menu.clone();
        let sent = self.model.choose(&menu, id);
        self.send(sent, cx);
        self.close_popup(cx);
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
            }
            return;
        }
        match event.what {
            What::Activate => match id {
                "deskbar.clock" => self.toggle_popup(id, Which::Clock, cx),
                "tray.volume" => self.toggle_popup(id, Which::Volume, cx),
                "deskbar.missed" => self.toggle_popup(id, Which::Missed, cx),
                "deskbar.changes" => self.act(Act::Changes, cx),
                _ => {
                    if let Some(number) = id.strip_prefix("deskbar.workspace.") {
                        if let Ok(number) = number.parse() {
                            self.act(Act::Workspace(number), cx);
                        }
                    } else {
                        match self.model.menu_of(id) {
                            Some(Which::Window(window)) => self.act(Act::Line(window), cx),
                            Some(Which::Item(key)) => {
                                self.act(Act::Item(key, ItemUse::Activate), cx);
                            }
                            _ => {}
                        }
                    }
                }
            },
            What::Scroll { dy, .. } if dy != 0.0 => {
                let up = dy < 0.0;
                if id == "tray.volume" {
                    if let Some(sound) = self.model.system().sound {
                        let volume = if up {
                            sound.volume.saturating_add(5).min(100.max(sound.volume))
                        } else {
                            sound.volume.saturating_sub(5)
                        };
                        self.act(Act::Wish(Wish::Volume(volume)), cx);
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
            name: "deskbar".into(),
            layer: Layer::Top,
            sides: [true, true, false, false],
            keyboard: BarKeyboard::OnDemand,
            ..doma_toolkit::Bar::default()
        };
        let mut windows = vec![WindowSpec::bar(
            BAR,
            bar,
            Extent::FitHeight(look.size.deskbar.width),
        )];
        if let Some(popup) = &self.popup {
            // Each has a key of its own, so that one never turns into another.
            let key = format!("{}.menu", popup.anchor);
            windows.push(WindowSpec::popup(
                key,
                BAR,
                popup.anchor.as_str(),
                Extent::Fit,
            ));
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
            _ => self.popup_event(event, cx),
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::News(news) => self.hear(news, cx),
            Msg::Read(read) => self.pictures.learn(read),
        }
    }

    fn desktop(&mut self, line: &ToProgram, cx: &mut Cx<Msg>) {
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
