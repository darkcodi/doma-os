//! The windows of the notifications: one for each, below each other, beside the Deskbar.

use crate::desk::{Act, Picture as Desk};
use crate::model::{Notice, Saved};
use crate::view::{self, GAP, Height};
use doma_deskbar::model::apps::Icon;
use doma_deskbar::model::tray::Picture as Drawing;
use doma_deskbar::pictures::{self, Pictures};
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
    /// This one is so high.
    Height(u32, f32),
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
    /// How high each one is, as soon as it has been drawn, and who hears of it.
    heights: HashMap<u32, f32>,
    measured: HashMap<u32, Height>,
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
                shown: Vec::new(),
                saved: saved.clone(),
            },
            acts: begin(saved, cx),
            pictures: Pictures::default(),
            sent: HashMap::new(),
            heights: HashMap::new(),
            measured: HashMap::new(),
            sender: cx.sender(),
            under: None,
        }
    }

    fn show(&mut self, desk: Desk, cx: &mut Cx<Msg>) {
        self.desk = desk;
        let there = |id: &u32| self.desk.shown.iter().any(|notice| notice.id == *id);
        self.heights.retain(|id, _| there(id));
        self.measured.retain(|id, _| there(id));
        for notice in &self.desk.shown {
            let (id, sender) = (notice.id, self.sender.clone());
            self.measured
                .entry(id)
                .or_insert_with(|| Height::new(move |height| sender.send(Msg::Height(id, height))));
        }
        // Nothing says that the pointer has left a window that is gone.
        if self.under.is_some_and(|id| !there(&id)) {
            self.under = None;
            (self.acts)(Act::Hover(false), String::new());
        }
        let mut before = std::mem::take(&mut self.sent);
        let mut files = Vec::new();
        for notice in &self.desk.shown {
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
        let mut top = GAP;
        // The next one comes as soon as it is known where it goes, which takes a frame.
        let known = |notice: &&Notice| self.heights.contains_key(&notice.id);
        let count = self.desk.shown.iter().take_while(known).count() + 1;
        self.desk
            .shown
            .iter()
            .take(count)
            .map(|notice| {
                let key = format!("{KEY}{}", notice.id);
                let deskbar = Look::built_in().size.deskbar.width;
                let bar = Bar {
                    name: key.clone(),
                    layer: Layer::Overlay,
                    sides: [true, true, false, false],
                    margins: [top.into(), (deskbar + GAP).into(), 0.0.into(), 0.0.into()],
                    ..Bar::default()
                };
                top += self.heights.get(&notice.id).copied().unwrap_or(0.0) + GAP;
                WindowSpec::bar(key, bar, view::width())
            })
            .collect()
    }

    fn stays_without_windows(&self) -> bool {
        true
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        let Some(notice) = self.find(window) else {
            return View::new();
        };
        let (picture, name) = match &notice.picture {
            Drawing::Icon(Icon::File(path)) => (self.pictures.get(path), "app"),
            Drawing::Icon(Icon::Look(name)) => (None, name.as_str()),
            Drawing::Pixels(_) => (
                self.sent.get(&notice.id).map(|(_, ready)| ready.clone()),
                "app",
            ),
        };
        let Some(height) = self.measured.get(&notice.id) else {
            return View::new();
        };
        view::notice(notice, picture, name, height.clone(), cx)
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let Some(id) = self.find(&event.window).map(|notice| notice.id) else {
            return;
        };
        match event.what {
            What::Hover(true) if event.id.starts_with("notifications.item.") => {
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
            Msg::Height(id, height) => {
                if self.desk.shown.iter().any(|notice| notice.id == id) {
                    self.heights.insert(id, height);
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
