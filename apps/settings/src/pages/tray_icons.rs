//! Changing a place is a draft until OK. The taskbar still knows about hidden apps.

use crate::desk::Desk;
use crate::page::{Cx, Latest, Page};
use crate::service::{Fault, FaultKind};
use crate::view::tray_icons as view;
use doma_taskbar::model::tray::Picture;
use doma_taskbar::pictures;
use doma_taskbar::tray_icons::{Place, Row, changes, inventory};
use doma_toolkit::{Event, View, ViewCx};
use std::collections::BTreeMap;
use std::sync::Arc;

pub enum Msg {
    Apps(u64, Vec<Row>),
    Saved(Result<(), Fault>),
}

#[derive(Default)]
pub struct TrayIcons {
    reading: Latest,
    apps: Vec<Row>,
    pub pictures: BTreeMap<String, Arc<doma_look::Picture>>,
    draft: BTreeMap<String, Place>,
    pub saving: bool,
    done: bool,
}

impl TrayIcons {
    /// A change made elsewhere is visible unless the owner picked a place here.
    pub fn rows(&self, desk: &Desk) -> Vec<Row> {
        let Some(setup) = desk.setup() else {
            return Vec::new();
        };
        let mut rows = inventory(setup, &self.apps);
        for row in &mut rows {
            if let Some(place) = self.draft.get(&row.key) {
                row.place = *place;
            }
        }
        rows
    }

    pub fn ready(&self, desk: &Desk) -> bool {
        desk.setup().is_some() && !self.saving
    }

    pub fn choose(&mut self, key: &str, place: Place) {
        self.draft.insert(key.into(), place);
    }

    pub fn defaults(&mut self, desk: &Desk) {
        self.draft = self
            .rows(desk)
            .into_iter()
            .map(|row| (row.key, Place::Tray))
            .collect();
    }

    pub fn accept(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let Some(setup) = desk.setup() else { return };
        let save = changes(setup, &self.rows(desk));
        if save.is_empty() {
            self.done = true;
        } else {
            self.saving = true;
            cx.apply_then(save, Msg::Saved);
        }
    }
}

impl Page for TrayIcons {
    type Msg = Msg;

    fn key(&self) -> &'static str {
        "tray-icons"
    }

    fn show(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        self.done = false;
        let reading = self.reading.next();
        let apps = desk.service().tray_icons();
        // When the taskbar is away, the system and saved icons can still be restored.
        cx.ask(async move { Msg::Apps(reading, apps.await.unwrap_or_default()) });
    }

    fn hide(&mut self) {
        self.reading.forget();
        self.apps.clear();
        self.pictures.clear();
        self.draft.clear();
    }

    fn message(&mut self, message: Msg, _: &Desk, cx: &mut Cx<Msg>) {
        match message {
            Msg::Apps(reading, apps) => {
                if !self.reading.is(reading) {
                    return;
                }
                for row in &apps {
                    if let Picture::Pixels(pixels) = &row.picture {
                        let picture =
                            pictures::from_rgba(pixels.width, pixels.height, &pixels.rgba);
                        self.pictures.insert(row.key.clone(), Arc::new(picture));
                    }
                }
                self.apps = apps;
            }
            Msg::Saved(result) => {
                self.saving = false;
                match result {
                    Ok(()) => self.done = true,
                    Err(why) if why.kind == FaultKind::Declined => {}
                    Err(why) => cx.report(why),
                }
            }
        }
    }

    fn has_window(&self) -> bool {
        !self.done
    }

    fn waits_for_answer(&self) -> bool {
        self.saving
    }

    fn view(&self, desk: &Desk, cx: &ViewCx) -> View {
        view::view(self, desk, cx)
    }

    fn event(&mut self, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
        if self.ready(desk) {
            view::event(self, event, desk, cx);
        }
    }
}
