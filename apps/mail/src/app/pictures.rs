//! A download belongs to a single visit to the reading pane. Neither a
//! rendering result nor an earlier answer can authorize another message.
use super::{Dialog, Preview, Window};
use crate::{
    fetch,
    render::Pane,
    worker::{Msg, Request},
};
use doma_mail_core::{Error, Result};
use doma_toolkit::{Cx, Event, Picture, Sender, Value, What};
use std::{
    cell::Cell,
    collections::BTreeMap,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

pub type Images = BTreeMap<String, Picture>;
pub type Frame = (Picture, Vec<String>);
const LIMIT: usize = 32 << 20;
const MAX_SITES: usize = 32;

#[derive(Default)]
pub struct Pictures {
    pub links: Vec<String>,
    pub images: Images,
    pub active: Option<Batch>,
    pub failed: bool,
    pub rendering: Option<(u64, Pane)>,
    reflow: Option<Sender<Msg>>,
    pane: Cell<Option<Pane>>,
    // Many pictures can arrive while the helper draws the previous ones.
    drawn: usize,
}

impl Pictures {
    // A move between displays can change the scale without a resize event.
    // Only the real reading pane asks for work, and only when its size changes.
    pub fn fit(&self, pane: Pane) {
        if let Some(tell) = &self.reflow
            && self.pane.replace(Some(pane)) != Some(pane)
            && self.rendering.is_none()
        {
            tell.send(Msg::Reflow);
        }
    }

    pub fn stop(&mut self) {
        if let Some(batch) = self.active.take() {
            batch.stop.cancel();
        }
        self.failed = false;
    }

    pub fn missing(&self) -> impl Iterator<Item = &String> {
        self.links
            .iter()
            .filter(|url| !self.images.contains_key(*url))
    }
}

impl Drop for Pictures {
    fn drop(&mut self) {
        self.stop();
    }
}

pub struct Batch {
    pub done: usize,
    ticket: u64,
    stop: Arc<fetch::Cancel>,
}

pub struct Download {
    pub ticket: u64,
    pub urls: Vec<String>,
    pub stop: Arc<fetch::Cancel>,
    pub available: usize,
}

pub struct Update {
    pub ticket: u64,
    pub image: Option<(String, Picture)>,
    pub last: bool,
}

/// Download on a separate thread. An unreachable picture host must not hold
/// up a Gmail command. Never put message URLs in diagnostics.
pub fn connect(tell: Sender<Msg>) -> mpsc::Sender<Download> {
    let (send, receive) = mpsc::channel::<Download>();
    let _ = std::thread::Builder::new()
        .name("Mail pictures".into())
        .spawn(move || {
            for batch in receive {
                let mut available = batch.available;
                let end = Instant::now() + Duration::from_secs(60);
                let count = batch.urls.len();
                for (index, url) in batch.urls.into_iter().enumerate() {
                    if batch.stop.cancelled() {
                        break;
                    }
                    let image = if Instant::now() < end && available != 0 {
                        fetch::get(&url, &batch.stop).ok().and_then(|picture| {
                            available = available.checked_sub(picture.pixels.len() * 4)?;
                            Some((url, picture))
                        })
                    } else {
                        None
                    };
                    if batch.stop.cancelled() {
                        break;
                    }
                    let last = index + 1 == count || available == 0 || Instant::now() >= end;
                    tell.send(Msg::Picture(Update {
                        ticket: batch.ticket,
                        image,
                        last,
                    }));
                    if last {
                        break;
                    }
                }
            }
        });
    send
}

impl Window {
    pub fn show_formatting(&mut self, cx: &Cx<Msg>) {
        let Some(preview) = &mut self.preview else {
            return;
        };
        if preview.rendered.is_some() {
            preview.pictures = Pictures::default();
            preview.rendered = None;
        } else if preview.message.html.is_some() {
            preview.pictures.reflow = Some(cx.sender());
        }
    }

    pub fn draw_message(&mut self) {
        let Some(preview) = &mut self.preview else {
            return;
        };
        if preview.pictures.rendering.is_some() {
            return;
        }
        let Some(html) = preview.message.html.clone() else {
            return;
        };
        let Some(pane) = preview.pictures.pane.get() else {
            return;
        };
        self.serial += 1;
        let ticket = self.serial;
        preview.pictures.rendering = Some((ticket, pane));
        preview.pictures.drawn = preview.pictures.images.len();
        let images = preview.pictures.images.clone();
        self.ask(Request::Render(ticket, html, pane, images));
    }

    pub fn formatted(&mut self, ticket: u64, result: Result<Frame>) {
        let Some(preview) = self.preview.as_mut() else {
            return;
        };
        let Some((current, pane)) = preview.pictures.rendering else {
            return;
        };
        if current != ticket {
            return;
        };
        let first = preview.rendered.is_none();
        let pictures = &mut preview.pictures;
        pictures.rendering = None;
        if pictures.pane.get() != Some(pane) {
            self.draw_message();
            return;
        }
        let Ok((frame, urls)) = result else {
            preview.rendered = None;
            preview.pictures = Pictures::default();
            self.warning = Some(Error::Render.to_string());
            return;
        };
        preview.rendered = Some(Arc::new(frame));
        if first {
            // Treat the list from the isolated renderer as untrusted. Only
            // links present in this first frame can ever be fetched.
            for url in urls.into_iter().take(MAX_SITES) {
                if fetch::host(&url).is_some() && !pictures.links.contains(&url) {
                    pictures.links.push(url);
                }
            }
            if self.always() {
                self.load_pictures();
            }
        } else if pictures.drawn != pictures.images.len() {
            self.draw_message();
        }
    }

    pub fn request_pictures(&mut self) {
        if self.preview.as_ref().is_some_and(|p| {
            p.rendered.is_some()
                && p.pictures.active.is_none()
                && p.pictures.missing().next().is_some()
        }) {
            self.dialog = Some(Dialog::Pictures { remember: false });
        }
    }

    pub fn picture_dialog(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let Some(Dialog::Pictures { remember }) = self.dialog.as_mut() else {
            return;
        };
        match (event.id.as_str(), event.what) {
            ("pictures.only", What::Change(Value::Bool(true))) => *remember = false,
            ("pictures.remember", What::Change(Value::Bool(true))) => *remember = true,
            ("pictures.cancel", What::Activate) | (_, What::Cancel | What::Close) => {
                self.dialog = None;
            }
            ("pictures.allow", What::Activate) => {
                let save = *remember;
                self.dialog = None;
                if save && !self.always() {
                    self.remember_pictures(true, cx);
                }
                self.load_pictures();
            }
            _ => {}
        }
    }

    pub fn retry_pictures(&mut self) {
        if self.preview.as_ref().is_some_and(|p| p.pictures.failed) {
            self.load_pictures();
        }
    }

    pub fn cancel_pictures(&mut self) {
        if let Some(preview) = &mut self.preview {
            preview.pictures.stop();
        }
    }

    fn load_pictures(&mut self) {
        let Some(Preview {
            rendered: Some(_),
            pictures,
            ..
        }) = &mut self.preview
        else {
            return;
        };
        if pictures.active.is_some() || self.prefs.changing() {
            return;
        }
        let urls: Vec<_> = pictures.missing().cloned().collect();
        if urls.is_empty() {
            return;
        }
        self.serial += 1;
        let ticket = self.serial;
        let stop = Arc::default();
        let bytes: usize = pictures.images.values().map(|p| p.pixels.len() * 4).sum();
        let request = Download {
            ticket,
            urls,
            stop: Arc::clone(&stop),
            available: LIMIT.saturating_sub(bytes),
        };
        if self
            .downloads
            .as_ref()
            .is_some_and(|tx| tx.send(request).is_ok())
        {
            pictures.active = Some(Batch {
                ticket,
                stop,
                done: pictures.images.len(),
            });
            pictures.failed = false;
        } else {
            pictures.failed = true;
        }
    }

    pub fn downloaded(&mut self, update: Update) {
        let Some(preview) = &mut self.preview else {
            return;
        };
        let pictures = &mut preview.pictures;
        let Some(batch) = &mut pictures.active else {
            return;
        };
        if update.ticket != batch.ticket {
            return;
        }
        batch.done += 1;
        let refresh = if let Some((url, picture)) = update.image {
            pictures.images.insert(url, picture);
            true
        } else {
            false
        };
        if update.last {
            pictures.active = None;
            pictures.failed = pictures.images.len() < pictures.links.len();
        }
        if refresh {
            self.draw_message();
        }
    }
}
