//! A download belongs to a single visit to the reading pane. Neither a
//! rendering result nor an earlier answer can authorize another message.
use super::{Dialog, Preview, Window};
use crate::{
    fetch,
    render::Pane,
    worker::{Msg, Request},
};
use doma_mail_core::{Error, Message, PictureCache, Result};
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
    pub fn with(images: Images) -> Self {
        let mut pictures = Self::default();
        pictures.images = images;
        pictures
    }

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
    pub message: Arc<Message>,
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
                if !batch.stop.cancelled() {
                    let cache = PictureCache::open(&batch.message.header.id);
                    batch.run(cache, fetch::get, |update| tell.send(Msg::Picture(update)));
                }
            }
        });
    send
}

fn checked(cache: &PictureCache, url: &str, available: usize) -> Option<Picture> {
    let saved = cache.picture(url, available)?;
    Some(Picture {
        width: saved.width,
        height: saved.height,
        pixels: saved.pixels.into(),
    })
}

/// The Gmail worker supplies only pixels for visible sources in this exact
/// message. Search uses a different, text-only reader. No request is made.
pub fn cached(message: &Message, cache: &PictureCache) -> Images {
    let mut images = Images::new();
    let Some(html) = &message.html else {
        return images;
    };
    if html.len() > crate::render::INPUT || !cache.available_for(&message.header.id) {
        return images;
    }
    let mut available = LIMIT;
    for url in crate::render::sources(html) {
        if fetch::host(&url).is_some()
            && let Some(picture) = checked(cache, &url, available)
        {
            available -= picture.bytes().len();
            images.insert(url, picture);
        }
    }
    images
}

impl Download {
    pub fn run(
        self,
        mut cache: Option<PictureCache>,
        mut get: impl FnMut(&str, &fetch::Cancel) -> std::io::Result<(Picture, Option<u64>)>,
        mut notify: impl FnMut(Update),
    ) {
        let mut available = self.available;
        let end = Instant::now() + Duration::from_secs(60);
        let count = self.urls.len();
        for (index, url) in self.urls.into_iter().enumerate() {
            if self.stop.cancelled() {
                break;
            }
            // A previous visit may have finished saving after this preview
            // was prepared. Check again before even resolving the host.
            let image = cache
                .as_ref()
                .and_then(|c| checked(c, &url, available))
                .map(|picture| (picture, None))
                .or_else(|| {
                    (Instant::now() < end && available != 0 && !self.stop.cancelled())
                        .then(|| get(&url, &self.stop).ok())
                        .flatten()
                })
                .and_then(|(picture, until)| {
                    available = available.checked_sub(picture.bytes().len())?;
                    if let (Some(cache), Some(until)) = (&mut cache, until)
                        && !self.stop.cancelled()
                    {
                        let _ = cache.save(
                            &self.message,
                            &url,
                            (picture.width, picture.height, &picture.pixels),
                            until,
                        );
                    }
                    Some((url, picture))
                });
            if self.stop.cancelled() {
                break;
            }
            let last = index + 1 == count || available == 0 || Instant::now() >= end;
            notify(Update {
                ticket: self.ticket,
                image,
                last,
            });
            if last {
                break;
            }
        }
    }
}

impl Preview {
    pub fn show_formatting(&mut self, cx: &Cx<Msg>) {
        if self.rendered.is_some() {
            self.pictures = Pictures::with(std::mem::take(&mut self.pictures.images));
            self.rendered = None;
        } else if self.message.html.is_some() {
            self.pictures.reflow = Some(cx.sender());
        }
    }
}

impl Window {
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
            preview.pictures = Pictures::with(std::mem::take(&mut preview.pictures.images));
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
            pictures
                .images
                .retain(|url, _| pictures.links.contains(url));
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
            message,
            rendered: Some(_),
            pictures,
            ..
        }) = &mut self.preview
        else {
            return;
        };
        if message.header.id.all_mail
            || self.search.active()
            || pictures.active.is_some()
            || self.prefs.changing()
        {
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
            message: Arc::clone(message),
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
