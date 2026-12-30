//! Only the visible rows of the current Inbox can ask for a logo. Gather
//! one batch after layout has settled. Neither a preview, a search result,
//! the list's extra offscreen rows nor the layout review can start a lookup.
mod cache;
mod sender;
#[cfg(test)]
mod tests;

use crate::{
    app::{Dialog, Window},
    fetch::{self, Cancel},
    view::LIST,
    worker::Msg,
};
use doma_toolkit::*;
pub(crate) use sender::Site;
use sender::{Mark, sender};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

pub(crate) const SIDE: u32 = 64;
pub const DIALOG: &str = "logos";
const BATCH: usize = 32;

#[derive(Clone, PartialEq)]
struct Visible {
    account: String,
    sites: Vec<Site>,
}

pub(crate) struct Batch {
    visible: Visible,
    stop: Arc<Cancel>,
}

pub enum Notice {
    Visible,
    Found(Arc<Cancel>, Site, Arc<Picture>),
}

#[derive(Default)]
pub struct Logos {
    tell: Option<Sender<Msg>>,
    send: Option<mpsc::Sender<Batch>>,
    latest: RefCell<Option<Visible>>,
    waiting: Cell<bool>,
    active: Option<Arc<Cancel>>,
    pictures: HashMap<Site, Arc<Picture>>,
}

impl Drop for Logos {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Logos {
    pub fn connect(tell: Sender<Msg>) -> Self {
        let (send, receive) = mpsc::channel::<Batch>();
        let out = tell.clone();
        let _ = std::thread::Builder::new()
            .name("Mail logos".into())
            .spawn(move || {
                let mut recent = VecDeque::new();
                for batch in receive {
                    if batch.stop.cancelled() {
                        continue;
                    }
                    let cache = doma_mail_core::logo_folder(&batch.visible.account)
                        .ok()
                        .and_then(|folder| cache::Cache::open(folder).ok());
                    batch.run(cache.as_ref(), &mut recent, fetch::logo, |update| {
                        out.send(Msg::Logo(update))
                    });
                }
            });
        Self::with(tell, send)
    }

    fn with(tell: Sender<Msg>, send: mpsc::Sender<Batch>) -> Self {
        let mut logos = Self::default();
        logos.tell = Some(tell);
        logos.send = Some(send);
        logos
    }

    fn stop(&mut self) {
        if let Some(stop) = self.active.take() {
            stop.cancel();
        }
    }

    pub fn reset(&mut self) {
        self.stop();
        self.latest.take();
        self.pictures.clear();
    }

    pub fn watch(&self, app: &Window, cx: &ViewCx) {
        let Some(tell) = &self.tell else { return };
        if cx.is_trial() {
            return;
        }
        let visible = app.visible_logos(cx);
        if *self.latest.borrow() != visible {
            self.latest.replace(visible);
            if !self.waiting.replace(true) {
                tell.send(Msg::Logo(Notice::Visible));
            }
        }
    }

    pub fn received(&mut self, notice: Notice) {
        match notice {
            Notice::Visible => {
                self.waiting.set(false);
                self.stop();
                let Some(visible) = self.latest.borrow().clone() else {
                    return;
                };
                self.pictures.retain(|site, _| visible.sites.contains(site));
                let stop = Arc::new(Cancel::default());
                self.active = Some(stop.clone());
                if let Some(send) = &self.send {
                    let _ = send.send(Batch { visible, stop });
                }
            }
            Notice::Found(stop, site, picture) => {
                if self
                    .active
                    .as_ref()
                    .is_some_and(|active| Arc::ptr_eq(&stop, active))
                {
                    self.pictures.insert(site, picture);
                }
            }
        }
    }
}

impl Batch {
    /// One network request at a time, including all outstanding batches.
    /// A change of viewport cancels obsolete work. No retry timer.
    fn run(
        self,
        cache: Option<&cache::Cache>,
        recent: &mut VecDeque<Instant>,
        get: impl Fn(&Site, &Cancel) -> std::io::Result<Option<Picture>>,
        send: impl Fn(Notice),
    ) {
        let started = Instant::now();
        let mut missing = Vec::new();
        for site in self.visible.sites {
            if self.stop.cancelled() {
                return;
            }
            match cache.and_then(|cache| cache.read(&site)) {
                Some(Some(picture)) => {
                    send(Notice::Found(self.stop.clone(), site, Arc::new(picture)))
                }
                Some(None) => {}
                None => missing.push(site),
            }
        }
        for site in missing {
            while recent
                .front()
                .is_some_and(|time| time.elapsed() >= Duration::from_secs(60))
            {
                recent.pop_front();
            }
            if self.stop.cancelled()
                || recent.len() >= 40
                || started.elapsed() >= Duration::from_secs(45)
            {
                return;
            }
            recent.push_back(Instant::now());
            let Ok(picture) = get(&site, &self.stop) else {
                continue;
            };
            if self.stop.cancelled() {
                return;
            }
            if let Some(cache) = cache {
                let _ = cache.write(&site, picture.as_ref());
            }
            if let Some(picture) = picture {
                send(Notice::Found(self.stop.clone(), site, Arc::new(picture)));
            }
        }
    }
}

impl Window {
    pub fn logos_enabled(&self) -> bool {
        !self.prefs.changing()
            && self.prefs.current.as_ref().is_some_and(|settings| {
                settings
                    .logos
                    .iter()
                    .any(|account| Some(account.as_str()) == self.address())
            })
    }

    fn visible_logos(&self, cx: &ViewCx) -> Option<Visible> {
        if !self.ready || !self.logos_enabled() || self.dialog.is_some() || !cx.is_active() {
            return None;
        }
        let account = self.address()?;
        // Request a new view once the actual list viewport is known. List::show
        // deliberately includes extra rows for smooth scrolling.
        cx.room(LIST);
        let (at, port) = cx.scroll_place(LIST)?;
        let height = cx.px(cx.look().size.mail.letter).max(1);
        let top = cx.px(cx.look().size.list.top);
        let first = ((at.y - top).max(0) / height) as usize;
        let end = ((at.y + port.height - top).max(0) + height - 1) / height;
        cx.knows_part(
            LIST,
            (first as i32 * height + top).min(at.y)..end * height + top,
        );
        let mut sites = Vec::new();
        let rows = self
            .inbox
            .messages
            .get(first..(end as usize).min(self.inbox.messages.len()))?;
        for header in rows {
            if !header.id.all_mail
                && header.id.account == account
                && let Mark::Company(site) = sender(header)
                && !sites.contains(&site)
            {
                sites.push(site);
                if sites.len() == BATCH {
                    break;
                }
            }
        }
        (!sites.is_empty()).then(|| Visible {
            account: account.to_owned(),
            sites,
        })
    }

    pub fn logo_dialog(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let Some(Dialog::Logos(enabled)) = &mut self.dialog else {
            return;
        };
        match (event.id.as_str(), event.what) {
            ("logos.enabled", What::Change(Value::Bool(value))) => *enabled = value,
            ("logos.ok", What::Activate) => {
                let allow = *enabled;
                self.dialog = None;
                if allow != self.logos_enabled()
                    && !self.prefs.changing()
                    && let Some(account) = self.address().map(str::to_owned)
                    && let Some(settings) = &mut self.prefs.current
                {
                    if allow {
                        settings.logos.push(account);
                    } else {
                        self.logos.reset();
                        settings.logos.retain(|a| a != &account);
                    }
                    self.save_choices(cx);
                }
            }
            ("logos.cancel", What::Activate) | (_, What::Cancel | What::Close) => {
                self.dialog = None
            }
            _ => {}
        }
    }
}

pub fn settings(app: &Window, enabled: bool, cx: &ViewCx) -> View {
    let words = column([
        text(app.address().unwrap_or_default()).strong().cut_end(),
        check_box("logos.enabled", "Look up sender logos automatically", enabled).first_focus(),
        paragraph("For senders visible in this Inbox, Mail asks Icon Horse for a logo using the main domain, such as example.org. Mail never sends email addresses or message text."),
        paragraph("Icon Horse logs the domain, your IP address and the time. Each week it deletes entries older than 90 days. Mail saves logos on this computer."),
    ]).gap(cx.look().size.unit * 2.5);
    dialog(
        "mail",
        [words],
        [
            button("logos.ok", "OK").on_return(),
            button("logos.cancel", "Cancel").on_escape(),
        ],
    )
}
