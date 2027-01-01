//! The window of the notifications: a balloon above the taskbar, one at a time.

use crate::desk::{Act, Picture as Desk};
use crate::model::{Notice, Saved};
use crate::view::{self, Fold, Height};
use doma_taskbar::app::{BESIDE, above};
use doma_taskbar::model::apps::Icon;
use doma_taskbar::model::tray::Picture as Drawing;
use doma_taskbar::pictures::{self, Pictures};
use doma_toolkit::*;
use std::collections::HashMap;
use std::sync::Arc;

pub const APP: AppInfo = AppInfo {
    id: "notifications",
    name: "Notifications",
};

pub enum Msg {
    /// Something else to show.
    Desk(Box<Desk>),
    /// Icon files that were read.
    Read(Vec<(std::path::PathBuf, Option<Picture>)>),
    /// Its whole text is so high, whether it shows or not.
    TextHeight(u32, f32),
    /// The owner did something, and here is the token for the program that it leads to.
    Token(Act, String),
    /// Nobody needs the program any more.
    End,
}

/// Where acts go, each with an activation token, which may be empty.
pub type Acts = Box<dyn FnMut(Act, String)>;

pub struct Notifications {
    desk: Desk,
    acts: Acts,
    pictures: Pictures,
    /// Pictures that apps sent, ready to be drawn, by the number of the notification.
    sent: HashMap<u32, (Drawing, Arc<Picture>)>,
    /// Hears how high the text is.
    measured: HashMap<u32, Height>,
    /// How much of each text shows.
    folds: HashMap<u32, Fold>,
    sender: Sender<Msg>,
    /// The one under the pointer.
    under: Option<u32>,
}

impl Notifications {
    /// `begin` starts everything outside, with what was saved the last time.
    pub fn new(
        start: &Start,
        cx: &mut Cx<Msg>,
        begin: impl FnOnce(Saved, &mut Cx<Msg>) -> Acts,
    ) -> Notifications {
        let saved: Saved = start.saved_as();
        Notifications {
            desk: Desk {
                shown: None,
                saved: saved.clone(),
            },
            acts: begin(saved, cx),
            pictures: Pictures::default(),
            sent: HashMap::new(),
            measured: HashMap::new(),
            folds: HashMap::new(),
            sender: cx.sender(),
            under: None,
        }
    }

    fn show(&mut self, desk: Desk, cx: &mut Cx<Msg>) {
        self.desk = desk;
        let there = |id: &u32| self.desk.shown.iter().any(|notice| notice.id == *id);
        self.measured.retain(|id, _| there(id));
        self.folds.retain(|id, _| there(id));
        if let Some(notice) = &self.desk.shown {
            let (id, sender) = (notice.id, self.sender.clone());
            let tell = move |height| sender.send(Msg::TextHeight(id, height));
            self.measured.entry(id).or_insert_with(|| Height::new(tell));
        }
        // Nothing says that the pointer has left a window that is gone.
        if self.under.is_some_and(|id| !there(&id)) {
            self.under = None;
            (self.acts)(Act::Hover(false), String::new());
        }
        let mut before = std::mem::take(&mut self.sent);
        let mut files = Vec::new();
        if let Some(notice) = &self.desk.shown {
            if let Some(Icon::File(path)) = &notice.app_icon {
                files.push(path.clone());
            }
            match &notice.picture {
                Drawing::Icon(Icon::File(path)) => files.push(path.clone()),
                Drawing::Icon(Icon::Look(_)) => {}
                Drawing::Pixels(pixels) => {
                    let ready = match before.remove(&notice.id) {
                        Some((from, ready)) if from == notice.picture => ready,
                        _ => Arc::new(pictures::from_rgba(
                            pixels.width,
                            pixels.height,
                            &pixels.rgba,
                        )),
                    };
                    self.sent.insert(notice.id, (notice.picture.clone(), ready));
                }
            }
        }
        let missing = self.pictures.missing(&files);
        if !missing.is_empty() {
            self.pictures.begun(&missing);
            cx.work(move || Msg::Read(pictures::read_all(missing)));
        }
    }

    /// Whether a click is there to read a long text: on its button, or on a notification that leads nowhere else.
    fn unfolds(&mut self, id: u32, opens: bool, clicked: &str) -> bool {
        let fold = self.folds.entry(id).or_default();
        let long = fold.is_long(Look::built_in());
        if !(clicked.starts_with("notifications.more.") || long && !opens) {
            return false;
        }
        // A second click doesn't take away what somebody is reading. The close box does.
        if !std::mem::replace(&mut fold.open, true) {
            (self.acts)(Act::Read(id), String::new());
        }
        true
    }

    fn find(&self, window: &str) -> Option<&Notice> {
        let id: u32 = window.strip_prefix(KEY)?.parse().ok()?;
        self.desk.shown.iter().find(|notice| notice.id == id)
    }
}

/// Before the number. It is also how the compositor knows the window.
const KEY: &str = "notifications.";

impl App for Notifications {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        let shown = self.desk.shown.iter().map(|notice| {
            let key = format!("{KEY}{}", notice.id);
            let bar = Bar {
                name: key.clone(),
                layer: Layer::Overlay,
                sides: [false, true, true, false],
                margins: [0.0, BESIDE, above(), 0.0].map(Into::into),
                // Its tail reaches into the taskbar.
                keeps_free: -1.0,
                ..Bar::default()
            };
            WindowSpec::bar(key, bar, Extent::Fit)
        });
        shown.collect()
    }

    fn stays_without_windows(&self) -> bool {
        true
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        let Some(notice) = self.find(window) else {
            return View::new();
        };
        let size = cx.look().size.icon_small;
        let pixels = |picture| image(picture, Fit::Whole).size(size, size);
        let draw = |name: &Icon| match name {
            Icon::Look(name) => Some(icon(name.as_str(), size)),
            Icon::File(path) => self.pictures.get(path).map(pixels),
        };
        let app_icon = notice.app_icon.as_ref().and_then(draw);
        // Some apps include their own icon in the message. Show that just once.
        let picture = match &notice.picture {
            Drawing::Icon(Icon::Look(name)) if name == "app" => None,
            Drawing::Icon(name) if Some(name) == notice.app_icon.as_ref() => None,
            Drawing::Icon(name) => draw(name),
            Drawing::Pixels(_) => self
                .sent
                .get(&notice.id)
                .map(|(_, ready)| pixels(ready.clone())),
        };
        let Some(text_height) = self.measured.get(&notice.id).cloned() else {
            return View::new();
        };
        // At another scale, the text has another height, and that is no news.
        let text_height = match cx.is_trial() {
            true => Height::new(|_| ()),
            false => text_height,
        };
        let fold = self.folds.get(&notice.id).copied().unwrap_or_default();
        view::notice(notice, app_icon, picture, text_height, fold, cx)
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let Some(notice) = self.find(&event.window) else {
            return;
        };
        let (id, opens) = (notice.id, notice.opens());
        match event.what {
            What::Hover(true) if event.id.starts_with("notifications.around.") => {
                self.under = Some(id);
                (self.acts)(Act::Hover(true), String::new());
            }
            What::Hover(false) if self.under == Some(id) => {
                self.under = None;
                (self.acts)(Act::Hover(false), String::new());
            }
            What::Activate => {
                let action = format!("notifications.action.{id}.");
                let act = if event.id.starts_with("notifications.close.") {
                    (self.acts)(Act::Close(id), String::new());
                    return;
                } else if let Some(key) = event.id.strip_prefix(&action) {
                    Act::Button(id, key.to_owned())
                } else if self.unfolds(id, opens, &event.id) {
                    return;
                } else {
                    Act::Click(id)
                };
                cx.activation_token(move |token| Msg::Token(act, token));
            }
            _ => {}
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::Desk(desk) => self.show(*desk, cx),
            Msg::Read(read) => self.pictures.learn(read),
            Msg::TextHeight(id, height) => {
                if self.desk.shown.iter().any(|notice| notice.id == id) {
                    self.folds.entry(id).or_default().height = Some(height);
                }
            }
            Msg::Token(act, token) => (self.acts)(act, token),
            Msg::End => cx.quit(),
        }
    }

    fn save(&self) -> serde_json::Value {
        serde_json::to_value(&self.desk.saved).unwrap_or_default()
    }
}
