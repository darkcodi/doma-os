//! The taskbar as an app: takes what happens to the [`model`](crate::model), and what the model wants to where it is done.

use crate::controls::{
    CHOOSE, CLOSED, DOWN, MARKED, OPENS, Place, REMOVE, RIGHT, SECONDARY, UNMARKED, UP,
};
use crate::engine::desktop;
use crate::model::apps::Icon;
use crate::model::changes::Saying;
use crate::model::menu::{Entry, Kind as Sort, Menu as Which};
use crate::model::programs::Named;
use crate::model::tray::{DARKEST, Key as Pressed, Picture as ItemPicture, Shows, Wish};
use crate::model::{Act, How, ItemUse, News, Order, Reply, Sent, Taskbar};
use crate::pictures::{self, Pictures};
use crate::view::{ARROW, Shown, behind_arrow, place_of};
use doma_desktop::ToProgram;
use doma_profile::Projection;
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
/// The button with the Start menu.
const START: &str = "taskbar.start";
const QUESTION: &str = "question";
/// The battery is nearly empty.
const BATTERY: &str = "battery";
/// Behind `Ctrl+Alt+Del`.
const BOX: &str = "box";
/// The dialog before the computer goes off.
const LEAVING: &str = "leaving";
/// The dialog that asks for the name of a folder.
const FOLDER: &str = "folder";
/// The slider that shows while a key moves it.
const LEVEL: &str = "taskbar.level";
/// The list behind `Super+P`.
const PROJECTION: &str = "taskbar.projection";
/// The number of a display on itself, while that list is open. The name of the display follows.
const NUMBER: &str = "screen-number@";
/// The question whether something stays that has made a display dark.
const STAYING: &str = "projection.trial";
/// What there is to say about changes.
const BALLOON: &str = "taskbar.balloon";
/// From a balloon to the right edge of the display.
pub const BESIDE: f32 = 6.0;
/// From the end of a balloon's tail to the lower edge of the display. It reaches a little into the bar.
pub fn above() -> f32 {
    Look::built_in().size.taskbar.height - 3.0
}
/// A popup closes by a press and would open again by the release that follows.
const SAME_CLICK: Duration = Duration::from_millis(400);

pub enum Msg {
    News(News),
    /// A tray click, with the token for that click and the original address of the icon.
    ActivateItem(String, String),
    /// Icon files that were read.
    Read(Vec<(PathBuf, Option<Picture>)>),
    /// It has shown long enough what keys have done, since one was pressed this many times.
    Shown(u32),
    /// The radio had enough time to follow its key.
    Turned(u32),
    /// So far is the sign for changes from the right edge of the bar.
    Place(f32),
    /// Changes come one after the other, and now they have settled.
    Say,
    /// The balloon with this number has shown long enough.
    Said(u32),
    /// The buttons of windows that want to be looked at get their other color.
    Blink,
    /// The message about the battery has a second less, if this is still the same count.
    Second(u32),
    /// The same for the question whether what the displays show stays.
    Staying(u32),
}

/// What is there after a restart. Whatever is missing has a default, and what a newer version added is ignored.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
struct Saved {
    /// The tray icons of other apps. Not every app announces its own a second time.
    items: Vec<String>,
    /// What balloons have said, so that nobody hears it twice.
    said: Vec<String>,
    /// The number of the balloon about the battery, if it has said that it is low.
    warned: Option<u32>,
}

/// Where orders go.
pub type Orders = Box<dyn FnMut(Sent)>;

/// Something below a control that is more than a menu.
struct Popup {
    parent: String,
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

/// The kernel turns the radios when their key is pressed, and NetworkManager and BlueZ notice a bit later. If nothing has
/// changed after this time, the window shows how it is all the same.
const TURNED: Duration = Duration::from_millis(800);

/// A balloon waits until nothing has changed for so long, and then stays for this time.
const SETTLED: Duration = Duration::from_secs(2);
const SAID: Duration = Duration::from_secs(12);

/// A button that wants to be looked at changes its color so many times and then stays dark.
const BLINKS: u32 = 6;
const BLINK: Duration = Duration::from_millis(500);

pub struct Bar {
    model: Taskbar,
    orders: Orders,
    popup: Option<Popup>,
    insertion: Option<(String, usize)>,
    /// What a key has just changed, and how many times one has.
    level: Option<Shows>,
    moved: u32,
    /// The key for a radio was pressed and the radio hasn't followed yet: what shows then, and how it was before.
    turning: Option<(Shows, [Option<bool>; 2])>,
    /// Which popup closed last, and when.
    closed: Option<(String, jiff::ZonedDateTime)>,
    /// How far the wheel has turned over a sign since the last step.
    wheel: Option<(String, f32)>,
    pictures: Pictures,
    /// The pictures that apps sent for their tray icons, ready to be drawn. By the key of the icon.
    items: HashMap<String, (ItemPicture, Arc<Picture>)>,
    /// The balloon that shows, and how many there were.
    balloon: Option<Saying>,
    balloons: u32,
    /// `Msg::Say` is on its way, and how many of them don't count because something has changed since.
    settling: u32,
    place: Place,
    /// Where the sign for changes is.
    place_at: f32,
    /// The windows that want to be looked at, and how many times their buttons still blink.
    calling: Vec<u64>,
    blinks: u32,
    /// How many times the message about the battery has begun to count.
    counts: u32,
    /// The same for the question about the displays.
    trials: u32,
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
        let mut model = Taskbar::new(cx.now().clone());
        for key in &saved.said {
            model.has_said(key);
        }
        model.has_warned(saved.warned);
        let sender = cx.sender();
        Bar {
            model,
            orders: begin(saved.items, cx),
            popup: None,
            insertion: None,
            level: None,
            moved: 0,
            turning: None,
            closed: None,
            wheel: None,
            pictures: Pictures::default(),
            items: HashMap::new(),
            balloon: None,
            balloons: 0,
            settling: 0,
            place: Place::new(move |at| sender.send(Msg::Place(at))),
            place_at: 0.0,
            calling: Vec::new(),
            blinks: 0,
            counts: 0,
            trials: 0,
        }
    }

    pub fn model(&self) -> &Taskbar {
        &self.model
    }

    fn hear(&mut self, news: News, cx: &mut Cx<Msg>) {
        if matches!(news, News::Builds(None))
            && self
                .popup
                .as_ref()
                .is_some_and(|popup| popup.menu == Which::Builds)
        {
            self.close_popup(cx);
        }
        let items = matches!(news, News::Items(_));
        let called = news == News::Called;
        let power = matches!(news, News::Power(_));
        let displays = matches!(news, News::Displays(..));
        if displays || matches!(news, News::Apps(_) | News::Pins(_)) {
            self.insertion = None;
        }
        let had_message = self.model.message().is_some();
        let key = match news {
            News::Key(key) => Some(key),
            _ => None,
        };
        // Some keyboards change their light by themselves, and only say so afterwards.
        let lit = |bar: &Bar| bar.model.system().keyboard_light;
        let light = lit(self);
        let sent = self.model.hear(news);
        if self
            .popup
            .as_ref()
            .is_some_and(|popup| popup.menu == Which::Tray)
            && behind_arrow(&self.model).next().is_none()
        {
            self.close_popup(cx);
        }
        if light.is_some() && lit(self).is_some() && light != lit(self) {
            self.show_level(Shows::Light, cx);
        }
        match key.and_then(|key| self.model.shows(key)) {
            Some(shows @ (Shows::Wifi | Shows::Bluetooth | Shows::Radios)) => {
                self.turning = Some((shows, self.model.radios()));
                self.moved = self.moved.wrapping_add(1);
                cx.after(TURNED, Msg::Turned(self.moved));
            }
            Some(shows) => self.show_level(shows, cx),
            None => {}
        }
        let radios = self.model.radios();
        if self.turning.is_some_and(|(_, before)| radios != before) {
            self.show_turned(cx);
        }
        if key == Some(Pressed::Missed) {
            self.toggle_popup(BAR, "taskbar.missed", Which::Missed, cx);
        }
        if called && self.model.is_by_key() {
            cx.focus(BAR, START);
        }
        if power {
            self.counts = self.counts.wrapping_add(1);
            self.wait_a_second(cx);
        }
        if displays {
            if self.popup.as_ref().is_some_and(|popup| {
                popup.parent.strip_prefix("taskbar@").is_some_and(|name| {
                    !self
                        .model
                        .together()
                        .parts
                        .iter()
                        .skip(1)
                        .any(|part| part == name)
                })
            }) {
                self.close_popup(cx);
            }
            self.trials = self.trials.wrapping_add(1);
            if self.model.staying().is_some() {
                cx.after(Duration::from_secs(1), Msg::Staying(self.trials));
            }
        }
        if matches!(key, Some(Pressed::Project(_))) {
            // It takes the keyboard, and nobody goes on in what is below it.
            self.close_popup(cx);
            self.level = None;
        }
        if !had_message && self.model.message().is_some() {
            // Nothing lies above it.
            self.close_popup(cx);
        }
        self.send(sent, cx);
        self.say(cx);
        self.call(cx);
        if items {
            self.take_pictures();
        }
        self.read_pictures(cx);
    }

    /// Keeps the balloon up to date, and gets the next one ready if there is something new to say.
    fn say(&mut self, cx: &mut Cx<Msg>) {
        if let Some(Saying { key, .. }) = self.balloon.take()
            && !self.model.gives_way(&key)
        {
            self.balloon = self.model.saying(&key);
        }
        if self.balloon.is_none() && self.model.next_saying().is_some() {
            self.settling += 1;
            cx.after(SETTLED, Msg::Say);
        }
    }

    fn say_now(&mut self, cx: &mut Cx<Msg>) {
        self.settling = self.settling.saturating_sub(1);
        // It would lie half below a menu. After that, it is its turn.
        if self.settling > 0 || self.balloon.is_some() || self.popup.is_some() {
            return;
        }
        let Some(saying) = self.model.next_saying() else {
            return;
        };
        self.model.has_said(&saying.key);
        // Whoever has them in front of him knows.
        if !self.model.looks_at_changes() {
            self.balloon = Some(saying);
            self.balloons = self.balloons.wrapping_add(1);
            cx.after(SAID, Msg::Said(self.balloons));
        }
    }

    /// The buttons of windows that newly want to be looked at begin to blink.
    fn call(&mut self, cx: &mut Cx<Msg>) {
        let rows = self.model.rows().into_iter();
        let calling: Vec<u64> = rows
            .filter(|row| row.attention && !row.front)
            .map(|row| row.id)
            .collect();
        if calling.iter().any(|id| !self.calling.contains(id)) {
            // One that is on its way goes on for the new one as well.
            if self.blinks == 0 {
                cx.after(BLINK, Msg::Blink);
            }
            self.blinks = BLINKS;
        }
        self.calling = calling;
    }

    /// Only while the message about the battery is there.
    fn wait_a_second(&self, cx: &mut Cx<Msg>) {
        if self.model.counts() {
            cx.after(Duration::from_secs(1), Msg::Second(self.counts));
        }
    }

    /// The radio is on or off now, or it stays as it was.
    fn show_turned(&mut self, cx: &mut Cx<Msg>) {
        if let Some((shows, _)) = self.turning.take() {
            self.show_level(shows, cx);
        }
    }

    /// Shows for a moment what a key has done, without taking the keyboard from anybody. Not beside the menu that shows the
    /// same.
    fn show_level(&mut self, shows: Shows, cx: &mut Cx<Msg>) {
        let same = match shows {
            Shows::Volume => Which::Volume,
            Shows::Brightness => Which::Night,
            Shows::Wifi => Which::Wifi,
            Shows::Bluetooth => Which::Bluetooth,
            // No menu has these.
            Shows::Light | Shows::Microphone | Shows::Touchpad(_) | Shows::Radios => Which::Start,
        };
        let open = self.popup.as_ref().map(|popup| &popup.menu);
        if same != Which::Start && open == Some(&same) {
            return;
        }
        self.level = Some(shows);
        self.moved = self.moved.wrapping_add(1);
        cx.after(SHOWN, Msg::Shown(self.moved));
    }

    fn act(&mut self, act: Act, cx: &mut Cx<Msg>) {
        let sent = self.model.act(act);
        self.send(sent, cx);
    }

    fn send(&mut self, sent: Vec<Sent>, cx: &mut Cx<Msg>) {
        for sent in sent {
            if let Order::Copy(text) = sent.order {
                cx.copy(text);
                self.model.hear(News::Answer(sent.ticket, Ok(Reply::Done)));
                continue;
            }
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
        wanted.extend(self.model.rows().iter().filter_map(|row| file(&row.icon)));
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
        // Those in the Start menu as well, so that it opens complete.
        wanted.extend(self.model.installed().filter_map(|app| file(&app.icon)));
        let missing = self.pictures.missing(&wanted);
        if !missing.is_empty() {
            self.pictures.begun(&missing);
            cx.work(move || Msg::Read(pictures::read_all(missing)));
        }
    }

    fn toggle_popup(&mut self, parent: &str, anchor: &str, menu: Which, cx: &mut Cx<Msg>) {
        let was_open = self
            .popup
            .as_ref()
            .is_some_and(|popup| popup.anchor == anchor && popup.parent == parent);
        self.close_popup(cx);
        let just_closed = self.closed.take().is_some_and(|(other, when)| {
            let since = cx.now().duration_since(&when);
            other == anchor && since.unsigned_abs() < SAME_CLICK
        });
        if was_open || just_closed {
            return;
        }
        self.level = None;
        self.balloon = None;
        let sent = self.model.opened(&menu);
        self.send(sent, cx);
        self.popup = Some(Popup {
            parent: parent.into(),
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
            self.say(cx);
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
        if popup.menu == Which::Tray {
            return behind_arrow(&self.model).collect();
        }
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
            "tray.keyboard-light.level" => match self.model.system().keyboard_light {
                Some(light) => Wish::Light((u32::from(level) * light.most + 50) / 100),
                None => return,
            },
            _ => Wish::Volume(level),
        };
        self.act(Act::Wish(wish), cx);
    }

    /// Something happened in the open popup.
    fn popup_event(&mut self, mut event: Event, cx: &mut Cx<Msg>) {
        let Some(popup) = &mut self.popup else {
            return;
        };
        match event.what {
            What::Close => {
                self.closed = Some((popup.anchor.clone(), cx.now().clone()));
                self.close_popup(cx);
            }
            What::Cancel => self.close_popup(cx),
            _ if popup.menu == Which::Tray => {
                if let What::Key(press) = &event.what
                    && press.mods.is_none()
                    && matches!(press.key, Key::Left | Key::Right | Key::Up | Key::Down)
                {
                    popup.hot = Some(event.id);
                    self.step(matches!(press.key, Key::Right | Key::Down), cx);
                    return;
                }
                // Menus belong to the icon in the popup. Opening a window or a panel
                // closes the popup and goes through the bar on the same display.
                if event.what == What::Activate
                    || matches!(&event.what, What::Custom(what) if what.as_str() == Some(SECONDARY))
                {
                    event.window = popup.parent.clone();
                    self.close_popup(cx);
                }
                self.bar_event(event, cx);
            }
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
        let Some(popup) = &mut self.popup else { return };
        if let Which::Clock(calendar) = &mut popup.menu
            && calendar.browse(self.model.now(), id)
        {
            return;
        }
        let menu = popup.menu.clone();
        let entries = self.model.menu(&menu);
        let act = Entry::find(&entries, id).and_then(|entry| entry.act.as_ref());
        // Whoever reads one or takes it off the list goes on with the others.
        let stays = matches!(
            act,
            Some(Act::ReadMissed(_) | Act::ForgetMissed(_) | Act::MarkAllRead)
        );
        let before = matches!(act, Some(Act::ForgetMissed(_))).then(|| self.lines());
        let sent = self.model.choose(&menu, id);
        self.send(sent, cx);
        if !stays || !self.model.has_missed() {
            self.close_popup(cx);
            self.model.let_go();
            return;
        }
        if matches!(act, Some(Act::ReadMissed(_)))
            && let Some(popup) = &self.popup
        {
            // Reveal the newly expanded row, including its buttons.
            cx.focus(popup.key(), id);
        }
        // Only dismissal moves the mark. Reading the last unread entry also disables a button.
        let Some(before) = before else { return };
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

    /// The Start menu closes before Search opens. Tell it which bar the owner used, even if the active window is elsewhere.
    fn send_from_bar(&mut self, window: &str, mut sent: Vec<Sent>, cx: &mut Cx<Msg>) {
        if let [first, _, ..] = self.model.together().parts.as_slice() {
            let display = window.strip_prefix("taskbar@").unwrap_or(first);
            for Sent { order, .. } in &mut sent {
                if let Order::Open { app, files } = order
                    && app == "search"
                {
                    let name = crate::model::menu::in_address(display);
                    files.push(format!("doma:search-on/{name}"));
                }
            }
        }
        self.send(sent, cx);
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
                self.send_from_bar(&event.window, sent, cx);
                self.model.let_go();
            }
            return;
        }
        match event.what {
            What::Cancel => self.model.let_go(),
            // Typing in the Start menu means searching. The compositor holds back what follows until Search shows.
            What::Key(press) if id == START => {
                if let Key::Char(letter) = press.key {
                    let sent = self.model.act(Act::Search(letter.to_string()));
                    self.send_from_bar(&event.window, sent, cx);
                    self.model.let_go();
                }
            }
            What::Activate => match id {
                ARROW => self.toggle_popup(&event.window, id, Which::Tray, cx),
                "taskbar.clock" => {
                    self.toggle_popup(&event.window, id, Which::Clock(Default::default()), cx)
                }
                "tray.volume" => self.toggle_popup(&event.window, id, Which::Volume, cx),
                "tray.night-light" => self.toggle_popup(&event.window, id, Which::Night, cx),
                "tray.layout" => self.toggle_popup(&event.window, id, Which::Layout, cx),
                "tray.battery" => self.toggle_popup(&event.window, id, Which::Battery, cx),
                "tray.builds" => self.toggle_popup(&event.window, id, Which::Builds, cx),
                "taskbar.missed" => self.toggle_popup(&event.window, id, Which::Missed, cx),
                "taskbar.changes" => {
                    self.balloon = None;
                    self.act(Act::Changes, cx);
                    self.model.let_go();
                }
                "taskbar.show-desktop" => {
                    self.act(Act::ToggleDesktop, cx);
                    self.model.let_go();
                }
                _ => {
                    if let Some(app) = id.strip_prefix("taskbar.quick.") {
                        self.act(Act::Open(app.to_owned()), cx);
                    } else if let Some(window) = self.model.window_of(id) {
                        self.act(Act::Line(window), cx);
                    } else if let Some(Which::Item(key)) = self.model.menu_of(id) {
                        cx.activation_token(move |token| Msg::ActivateItem(key, token));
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
            What::Custom(what) if what.get("insertion").is_some() => {
                let edge = what["insertion"].as_u64().map(|n| n as usize);
                self.insertion = edge.map(|at| (event.window, at));
                if what["release"] == true {
                    self.insertion = None;
                    if let (Some(edge), Some(from), Some(app)) = (
                        edge,
                        what["from"].as_u64(),
                        id.strip_prefix("taskbar.quick."),
                    ) {
                        let to = edge - usize::from(edge > from as usize);
                        self.act(Act::MovePin(app.into(), to), cx);
                    }
                }
            }
            What::Custom(what) if what.as_str() == Some(RIGHT) => {
                self.close_popup(cx);
                if let Some(window) = self.model.window_of(id) {
                    self.act(Act::WindowMenu(window), cx);
                }
            }
            What::Custom(what) => match (self.model.menu_of(id), what.as_str()) {
                (Some(menu), Some(OPENS)) => {
                    // Keep the popup that owns this menu until the owner chooses a line.
                    if self
                        .popup
                        .as_ref()
                        .is_some_and(|popup| popup.key() != event.window)
                    {
                        self.close_popup(cx);
                    }
                    self.balloon = None;
                    let sent = self.model.opened(&menu);
                    self.send(sent, cx);
                }
                (Some(menu @ Which::Wifi), Some(CLOSED)) => {
                    let sent = self.model.closed(&menu);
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

    /// Something happened in the list behind `Super+P`. `Super` may be held meanwhile, so that it doesn't count for a key.
    fn projection_event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let sent = match event.what {
            What::Held(mods) => self.model.project_held(!mods.is_none()),
            What::Activate => {
                let at = event.id.strip_prefix("projection.");
                let at = at.and_then(|at| at.parse::<usize>().ok());
                match at.and_then(|at| Projection::ALL.get(at)) {
                    Some(show) => self.model.project(*show),
                    None => return,
                }
            }
            What::Key(press) => match press.key {
                Key::Down | Key::Tab | Key::Char('p') => return self.model.project_step(true),
                Key::Up => return self.model.project_step(false),
                Key::Return if !press.repeat => match self.model.choosing() {
                    Some(choosing) => self.model.project(choosing.chosen),
                    None => return,
                },
                Key::Escape => return self.model.project_nothing(),
                _ => return,
            },
            // A click elsewhere, the lock screen, or its display is gone.
            What::Cancel | What::Close | What::Active(false) => {
                return self.model.project_nothing();
            }
            _ => return,
        };
        self.send(sent, cx);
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
        let sizes = &look.size.taskbar;
        let bar = doma_toolkit::Bar {
            name: "taskbar".into(),
            // A window that fills the display covers the taskbar, but never the sign that somebody is watching.
            layer: match self.model.sharing() {
                Some(_) => Layer::Overlay,
                None => Layer::Top,
            },
            sides: [false, true, true, true],
            keeps_free: sizes.height,
            // On demand, only a click gives it the keyboard. A question has a window of its own, which needs it.
            keyboard: if self.model.is_by_key()
                && self.model.question().is_none()
                && self.model.message().is_none()
                && self.model.leaving().is_none()
                && self.model.naming().is_none()
                && !self.model.has_box()
                && self.model.staying().is_none()
                && self.model.choosing().is_none()
            {
                BarKeyboard::Exclusive
            } else {
                BarKeyboard::OnDemand
            },
            ..doma_toolkit::Bar::default()
        };
        // As wide as the display, whatever stands here.
        let size = Extent::Fixed(1440.0, sizes.height);
        let mut windows = vec![WindowSpec::bar(BAR, bar.clone(), size)];
        // The original bar follows the first display. Each extra one is bound to its own output.
        for display in self.model.together().parts.iter().skip(1) {
            let key = format!("taskbar@{display}");
            let other = doma_toolkit::Bar {
                name: key.clone(),
                display: Some(display.clone()),
                keyboard: BarKeyboard::OnDemand,
                ..bar.clone()
            };
            windows.push(WindowSpec::bar(key, other, size));
        }
        if let Some(popup) = &self.popup {
            let anchor = match popup.menu {
                Which::Tray
                | Which::Clock(_)
                | Which::Volume
                | Which::Night
                | Which::Layout
                | Which::Battery
                | Which::Builds
                | Which::Missed => place_of(&popup.anchor),
                _ => popup.anchor.clone(),
            };
            windows.push(WindowSpec::popup(
                popup.key(),
                &popup.parent,
                anchor,
                Extent::Fit,
            ));
        }
        if self.level.is_some() {
            let bar = doma_toolkit::Bar {
                name: LEVEL.into(),
                // A film that fills the display is where the keys are used most.
                layer: Layer::Overlay,
                // In the middle, where it covers nothing of the taskbar.
                sides: [false, false, true, false],
                margins: [0.0, 0.0, sizes.level[1], 0.0].map(Into::into),
                ..doma_toolkit::Bar::default()
            };
            windows.push(WindowSpec::bar(LEVEL, bar, Extent::Fit));
        }
        if self.model.choosing().is_some() {
            let together = self.model.together();
            let parts = together
                .parts
                .iter()
                .filter(|_| !together.several.is_alone());
            for display in parts {
                let corner = look.size.projection.corner;
                let bar = doma_toolkit::Bar {
                    name: "screen-number".into(),
                    layer: Layer::Overlay,
                    // Where no icons are.
                    sides: [true, true, false, false],
                    margins: [corner, corner, 0.0, 0.0].map(Into::into),
                    display: Some(display.clone()),
                    ..doma_toolkit::Bar::default()
                };
                windows.push(WindowSpec::bar(
                    format!("{NUMBER}{display}"),
                    bar,
                    Extent::Fit,
                ));
            }
            // The last one that opens has the keyboard.
            let bar = doma_toolkit::Bar {
                name: PROJECTION.into(),
                // Also above a talk that fills the display, which is where it is needed most.
                layer: Layer::Overlay,
                keyboard: BarKeyboard::OnDemand,
                ..doma_toolkit::Bar::default()
            };
            windows.push(WindowSpec::bar(PROJECTION, bar, Extent::Fit).tells_held());
        }
        if self.balloon.is_some() {
            let bar = doma_toolkit::Bar {
                name: BALLOON.into(),
                sides: [false, true, true, false],
                margins: [0.0, BESIDE, above(), 0.0].map(Into::into),
                // The tail reaches into the bar.
                keeps_free: -1.0,
                ..doma_toolkit::Bar::default()
            };
            windows.push(WindowSpec::bar(BALLOON, bar, Extent::Fit));
        }
        if let Some(leaving) = self.model.leaving() {
            windows.push(WindowSpec::alert(LEAVING, leaving.how.words(), "").icon("shutdown"));
        }
        if let Some(naming) = self.model.naming() {
            let title = match naming.what {
                Named::NewFor(_) => "New folder",
                Named::Folder(_) => "Rename folder",
            };
            windows.push(WindowSpec::alert(FOLDER, title, "").icon("programs"));
        }
        if self.model.has_box() {
            windows.push(WindowSpec::alert(BOX, "Doma OS", "").icon("doma"));
        }
        if let Some(message) = self.model.message() {
            windows.push(WindowSpec::alert(BATTERY, message.title, "").icon(message.icon));
        }
        if self.model.staying().is_some() {
            windows.push(WindowSpec::alert(STAYING, "New display layout", "").icon("display"));
        }
        if let Some(question) = self.model.question() {
            windows.push(WindowSpec::alert(QUESTION, question.title, "").icon(question.icon));
        }
        windows
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        let items = self.shown();
        let shown = Shown {
            model: &self.model,
            insertion: self
                .insertion
                .as_ref()
                .filter(|(bar, _)| bar == window)
                .map(|(_, at)| *at),
            pictures: &self.pictures,
            items: &items,
            open: self
                .popup
                .as_ref()
                .filter(|popup| popup.parent == window || popup.key() == window)
                .map(|popup| popup.anchor.as_str()),
            hot: self.popup.as_ref().and_then(|popup| popup.hot.as_deref()),
            lit: self.blinks.is_multiple_of(2),
            place: (window == BAR).then_some(&self.place),
        };
        if let Some(display) = window.strip_prefix(NUMBER) {
            return shown.number_of(display, cx);
        }
        match (window, &self.popup, self.model.question()) {
            (BAR, ..) => shown.bar(cx),
            (name, ..) if name.starts_with("taskbar@") => shown.bar(cx),
            (PROJECTION, ..) => match self.model.choosing() {
                Some(choosing) => shown.projection(choosing, cx),
                None => View::new(),
            },
            (STAYING, ..) => match self.model.staying() {
                Some(staying) => shown.staying(&staying),
                None => View::new(),
            },
            (QUESTION, _, Some(question)) => shown.question(&question),
            (BOX, ..) => shown.box_of_five(),
            (BATTERY, ..) => match self.model.message() {
                Some(message) => shown.question(&message),
                None => View::new(),
            },
            (LEAVING, ..) => match self.model.leaving() {
                Some(leaving) => shown.leaving(leaving),
                None => View::new(),
            },
            (FOLDER, ..) => match self.model.naming() {
                Some(naming) => shown.naming(naming),
                None => View::new(),
            },
            (BALLOON, ..) => match &self.balloon {
                Some(saying) => shown.balloon(saying, self.place_at - BESIDE),
                None => View::new(),
            },
            (LEVEL, ..) => match self.level {
                Some(shows) => shown.level(shows, cx),
                None => View::new(),
            },
            (_, Some(popup), _) => shown.popup(&self.model.menu(&popup.menu), cx),
            _ => View::new(),
        }
    }

    fn menu(&self, _window: &str, id: &str) -> Vec<MenuItem> {
        let Some(menu) = self.model.menu_of(id) else {
            return Vec::new();
        };
        let mut items = items(&self.model.menu(&menu), &self.pictures);
        if menu == Which::Start {
            for item in &mut items {
                item.big = item.kind == MenuKind::Item;
            }
            items.insert(0, MenuItem::stripe("Doma OS", self.model.version()));
        }
        items
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        match event.window.as_str() {
            BAR => self.bar_event(event, cx),
            name if name.starts_with("taskbar@") => self.bar_event(event, cx),
            PROJECTION => self.projection_event(event, cx),
            STAYING => {
                let yes = match (event.what, event.id.as_str()) {
                    (What::Activate, "projection.keep") => true,
                    (What::Activate, "projection.go-back") | (What::Close, _) => false,
                    _ => return,
                };
                let sent = self.model.stays(yes);
                self.send(sent, cx);
            }
            window if window.starts_with(NUMBER) => {}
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
            BATTERY => {
                let mut buttons = self.model.message().into_iter().flat_map(|q| q.buttons);
                let button = match event.what {
                    What::Activate => buttons.find(|button| button.id == event.id),
                    What::Close => buttons.last(),
                    _ => None,
                };
                if let Some(button) = button {
                    self.act(button.act, cx);
                }
            }
            BOX => {
                let acts = match (event.what, event.id.as_str()) {
                    (What::Activate, "box.lock") => vec![Act::Dismiss, Act::Lock],
                    (What::Activate, "box.sign-out") => vec![Act::AskToSignOut],
                    (What::Activate, "box.shut-down") => vec![Act::AskToLeave],
                    (What::Activate, "box.tasks") => vec![Act::Dismiss, Act::Open("tasks".into())],
                    (What::Activate, "box.cancel") | (What::Close, _) => vec![Act::Dismiss],
                    _ => Vec::new(),
                };
                for act in acts {
                    self.act(act, cx);
                }
            }
            LEAVING => {
                let act = match (event.what, event.id.as_str()) {
                    (What::Change(Value::Choice(chosen)), "alert.how") => {
                        How::ALL.get(chosen).map(|how| Act::LeaveBy(*how))
                    }
                    (What::Activate, "alert.ok") => Some(Act::Leave),
                    (What::Activate, "alert.show-in-explorer") => Some(Act::ShowFiles),
                    (What::Activate, "alert.keep") => Some(Act::KeepRisky),
                    (What::Activate, "alert.let-go") => Some(Act::LetGoRisky),
                    (What::Activate, "alert.cancel") | (What::Close, _) => Some(Act::Dismiss),
                    _ => None,
                };
                if let Some(act) = act {
                    self.act(act, cx);
                }
            }
            FOLDER => {
                let within = |at: usize| {
                    let naming = self.model.naming()?;
                    // The first one is Programs itself.
                    let folder = at.checked_sub(1).and_then(|at| naming.others.get(at));
                    Some(Act::Within(folder.cloned().unwrap_or_default()))
                };
                let act = match (event.what, event.id.as_str()) {
                    (What::Change(Value::Text(name)), "folder.name") => {
                        Some(Act::Name(name.as_str().into()))
                    }
                    (What::Change(Value::Choice(at)), "folder.in") => within(at),
                    (What::Activate, "folder.ok") => Some(Act::NameDone),
                    (What::Activate, "folder.cancel") | (What::Close, _) => Some(Act::Dismiss),
                    _ => None,
                };
                if let Some(act) = act {
                    self.act(act, cx);
                }
            }
            BALLOON => {
                if event.what == What::Activate {
                    self.balloon = None;
                    self.act(Act::Changes, cx);
                }
            }
            LEVEL => {
                if let (What::Change(Value::Number(level)), Some(shows)) = (&event.what, self.level)
                {
                    self.slide(&event.id, *level, cx);
                    self.show_level(shows, cx);
                }
            }
            _ => self.popup_event(event, cx),
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::News(news) => self.hear(news, cx),
            Msg::ActivateItem(key, token) => self.act(Act::Item(key, ItemUse::Activate(token)), cx),
            Msg::Read(read) => self.pictures.learn(read),
            Msg::Shown(moved) if moved == self.moved => self.level = None,
            Msg::Shown(_) => {}
            Msg::Turned(moved) if moved == self.moved => self.show_turned(cx),
            Msg::Turned(_) => {}
            Msg::Place(at) => self.place_at = at,
            Msg::Say => self.say_now(cx),
            Msg::Said(number) if number == self.balloons => self.balloon = None,
            Msg::Said(_) => {}
            Msg::Second(counts) if counts == self.counts => {
                self.model.count();
                self.wait_a_second(cx);
            }
            Msg::Second(_) => {}
            Msg::Staying(trials) if trials == self.trials => {
                if self.model.staying_counts() {
                    cx.after(Duration::from_secs(1), Msg::Staying(trials));
                }
            }
            Msg::Staying(_) => {}
            Msg::Blink => {
                self.blinks = self.blinks.saturating_sub(1);
                if self.calling.is_empty() {
                    self.blinks = 0;
                }
                if self.blinks > 0 {
                    cx.after(BLINK, Msg::Blink);
                }
            }
        }
    }

    fn desktop(&mut self, line: &ToProgram, cx: &mut Cx<Msg>) {
        if *line == ToProgram::Super {
            // The compositor has just given the bar the keyboard for this.
            self.close_popup(cx);
            let sent = self.model.opened(&Which::Start);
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
            said: self.model.said(),
            warned: self.model.warned(),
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
                Sort::Check(on) => {
                    MenuItem::new(entry.id.as_str(), entry.text.as_str()).checked(on)
                }
                Sort::Strong => MenuItem::new(entry.id.as_str(), entry.text.as_str()).bold(),
                Sort::Layout(on) | Sort::Radio(on) => {
                    MenuItem::new(entry.id.as_str(), entry.text.as_str()).chosen(on)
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
            if entry.signs.iter().any(Option::is_some) {
                item.signs = entry.signs.to_vec();
            }
            item.value = entry.value.clone();
            item.children = items(&entry.children, pictures);
            item.more = items(&entry.more, pictures);
            // What a click does is bold, as in every menu of a right-click.
            if let Some(first) = item.more.first_mut()
                && entry.act.is_some()
            {
                first.bold = true;
            }
            item
        })
        .collect()
}
