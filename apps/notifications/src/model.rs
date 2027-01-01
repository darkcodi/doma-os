//! Which notification is on the screen, which ones wait for that, which were missed, and what a click on one leads to. Nothing
//! here draws, waits or talks to anyone: time is passed in, and what has to happen elsewhere comes back as [`Effect`]s.
//!
//! One shows at a time. Those that go by themselves come first, one after the other, and those that stay until somebody closes
//! them have the place while no other one needs it.

use crate::markup::{self, Span};
use crate::refused;
use crate::starts::ALLOW;
use doma_bus::types::{Missed, MissedButton};
use doma_taskbar::model::apps::Icon;
use doma_taskbar::model::plain;
use doma_taskbar::model::tray::Picture;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// Nobody waits for more than this. An older one goes to the missed ones to make room.
const MOST_SHOWN: usize = 5;
const MOST_MISSED: usize = 100;
const MOST_BUTTONS: usize = 4;
const LONGEST: Duration = Duration::from_secs(3600);
/// How long one stays at least after the pointer has left it.
const AFTER_HOVER: Duration = Duration::from_secs(2);

/// What an app wants to show.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Asked {
    /// Who it is on the bus.
    pub sender: String,
    /// The name of the app, for people.
    pub app: String,
    /// Its own icon from the list of apps, independently of the picture sent with this message.
    pub app_icon: Option<Icon>,
    /// Its short name or the ID of its desktop file.
    pub entry: Option<String>,
    /// Where a click leads if the app does nothing on one: `doma:explorer/show/~/Downloads/notes.txt`. That works after the
    /// app has ended, too.
    pub address: Option<String>,
    /// The number of the notification that this one takes the place of, or 0.
    pub replaces: u32,
    pub title: String,
    /// With markup.
    pub text: String,
    /// Key and label. A click on the notification itself is the one with the key `default`.
    pub actions: Vec<(String, String)>,
    pub urgency: Urgency,
    /// It means nothing any more once it is gone.
    pub transient: bool,
    /// Stays when one of its buttons is used.
    pub resident: bool,
    pub picture: Option<Picture>,
    /// Milliseconds. 0: until someone closes it. Less than that: up to Doma.
    pub timeout: i32,
    /// The app plays something itself, or wants silence.
    pub silent: bool,
    /// What the button [`ALLOW`] lets start. Nobody can send this, see [`crate::starts`].
    pub allows: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Urgency {
    Low,
    #[default]
    Normal,
    Critical,
}

impl Urgency {
    /// As it travels in the hint `urgency`. Unknown values are normal.
    pub fn from_byte(byte: u8) -> Urgency {
        match byte {
            0 => Urgency::Low,
            2 => Urgency::Critical,
            _ => Urgency::Normal,
        }
    }

    /// How long one is shown whose app has no opinion.
    fn time(self) -> Option<Duration> {
        match self {
            Urgency::Low => Some(Duration::from_secs(4)),
            Urgency::Normal => Some(Duration::from_secs(7)),
            Urgency::Critical => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Button {
    pub key: String,
    pub text: String,
}

/// A notification, checked and cut to size.
#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub id: u32,
    sender: String,
    pub app: String,
    pub app_icon: Option<Icon>,
    pub entry: Option<String>,
    /// See [`Asked::address`].
    address: Option<String>,
    pub title: String,
    pub text: Vec<Span>,
    /// Without `default`.
    pub buttons: Vec<Button>,
    /// The app does something on a click.
    default: bool,
    pub urgency: Urgency,
    transient: bool,
    resident: bool,
    pub picture: Picture,
    /// See [`Asked::allows`]. It isn't saved, because any program can write to that file.
    allows: Vec<String>,
    /// It has just come up, so **Allow** can't be used yet.
    pub is_fresh: bool,
    timeout: i32,
    /// When it came, RFC 3339.
    pub time: String,
}

impl Notice {
    /// A click on it leads somewhere.
    pub fn opens(&self) -> bool {
        self.default || self.address.is_some() || self.entry.is_some()
    }

    /// Whether a click in it lets something start.
    pub fn allows(&self) -> bool {
        !self.allows.is_empty()
    }

    /// Its app is gone, or was told that this is over. Nobody hears a button any more. Those that are an address don't need
    /// anybody.
    fn let_go(&mut self) {
        // The list of what may start and the guard are asked anew about these.
        let allows = !self.allows.is_empty();
        let stays = |key: &str| {
            app_of(key).is_some() || refused::is_button(key) || (allows && key == ALLOW)
        };
        self.buttons.retain(|button| stays(&button.key));
        self.default = false;
        self.sender.clear();
    }
}

/// One that is on the screen, or waits for that.
#[derive(Debug, Clone, PartialEq)]
struct Shown {
    notice: Notice,
    /// How long it shows. `None`: until someone closes it.
    time: Option<Duration>,
    /// When that is over, once it is on the screen.
    until: Option<Instant>,
    /// Somebody reads it, so nothing takes its place.
    held_open: bool,
    /// Independent of holding the balloon open. The list can mark it read while its time runs.
    new: bool,
}

impl Shown {
    fn new(notice: Notice) -> Shown {
        let time = match u64::try_from(notice.timeout) {
            Ok(0) => None,
            Ok(ms) => Some(Duration::from_millis(ms).min(LONGEST)),
            Err(_) => notice.urgency.time(),
        };
        Shown {
            notice,
            time,
            until: None,
            held_open: false,
            new: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Kept {
    notice: Notice,
    /// The owner hasn't seen it in the list yet.
    new: bool,
}

/// Why a notification is over, with the numbers of the standard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Expired = 1,
    Dismissed = 2,
    Closed = 3,
}

/// Something to tell or to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Tells the app that its notification is over.
    Closed {
        sender: String,
        id: u32,
        reason: Reason,
    },
    /// Tells the app that the owner chose this.
    Chosen {
        sender: String,
        id: u32,
        key: String,
    },
    /// The owner has clicked **Allow** beside something that wanted to start by itself.
    AllowStart(Vec<String>),
    /// The guard asks how far something that was refused may go, by its number.
    AllowFile(u64),
    /// Shows the app that a notification came from, or an address in one of Doma's.
    Open { app: String, files: Vec<String> },
    /// The list of missed ones is different.
    Missed,
    /// A new one has come that somebody should hear.
    Sound,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Notices {
    /// The one on the screen and those that wait for it, the oldest first.
    shown: Vec<Shown>,
    /// The one on the screen.
    now: Option<u32>,
    /// The oldest first.
    missed: Vec<Kept>,
    last: u32,
    locked: bool,
    /// The pointer is on them since then, so nothing goes away.
    held: Option<Instant>,
}

impl Notices {
    /// What is on the screen. [`Notices::go_on`] decides that.
    pub fn shown(&self) -> Option<&Notice> {
        self.on_screen().map(|shown| &shown.notice)
    }

    fn on_screen(&self) -> Option<&Shown> {
        let now = self.now?;
        self.shown.iter().find(|shown| shown.notice.id == now)
    }

    /// Brings the next one to the screen if the last one is gone, and lets its time begin. To be called after everything that
    /// has happened.
    pub fn go_on(&mut self, now: Instant) {
        let on_screen = self.on_screen();
        if on_screen.is_some_and(|shown| shown.held_open || shown.until.is_some())
            || (on_screen.is_some() && self.held.is_some())
        {
            return;
        }
        let next = self
            .shown
            .iter_mut()
            .min_by_key(|shown| shown.time.is_none());
        self.now = next.map(|next| {
            next.until = next.time.map(|time| now + time);
            next.notice.id
        });
    }

    /// How many are on the screen or wait for that.
    pub fn count(&self) -> usize {
        self.shown.len()
    }

    /// Nothing is on the screen, and nothing waits for it.
    pub fn is_quiet(&self) -> bool {
        self.shown.is_empty()
    }

    /// An app wants to show something. Returns its number.
    pub fn notify(&mut self, asked: Asked, now: Instant, time: String) -> (u32, Vec<Effect>) {
        let mut effects = Vec::new();
        let id = match asked.replaces {
            0 => self.next(),
            id => id,
        };
        // Not when an app changes what its notification says, such as how much of a file is there. And what isn't urgent, such
        // as the next song, says itself that it doesn't matter.
        let is_new = asked.replaces == 0;
        if is_new && !asked.silent && asked.urgency != Urgency::Low && !self.locked {
            effects.push(Effect::Sound);
        }
        let notice = check(asked, id, time);
        if self.take_missed(id).is_some() {
            effects.push(Effect::Missed);
        }
        if self.locked {
            self.shown.retain(|shown| shown.notice.id != id);
            effects.extend(self.leaves(notice, true));
        } else if let Some(shown) = self.shown.iter_mut().find(|s| s.notice.id == id) {
            // The desk already reports a change to the visible balloon. It can't see a
            // replacement waiting behind it, or the same text becoming unread again.
            if self.now != Some(id) || (!shown.new && shown.notice == notice) {
                effects.push(Effect::Missed);
            }
            // It stays where it is, and its time begins again.
            *shown = Shown::new(notice);
        } else {
            if self.shown.len() >= MOST_SHOWN {
                let waits = |s: &Shown| Some(s.notice.id) != self.now;
                let at = self
                    .shown
                    .iter()
                    .position(|s| waits(s) && s.notice.urgency != Urgency::Critical)
                    .or_else(|| self.shown.iter().position(waits))
                    .unwrap_or(0);
                let old = self.shown.remove(at);
                effects.extend(self.leaves(old.notice, old.new));
            }
            self.shown.push(Shown::new(notice));
        }
        self.go_on(now);
        (id, effects)
    }

    fn next(&mut self) -> u32 {
        loop {
            // Zero means "none" in the standard.
            self.last = self.last.checked_add(1).unwrap_or(1);
            let id = self.last;
            let used = self.shown.iter().any(|s| s.notice.id == id)
                || self.missed.iter().any(|m| m.notice.id == id);
            if !used {
                return id;
            }
        }
    }

    /// One goes from the screen without an answer.
    fn leaves(&mut self, mut notice: Notice, new: bool) -> Vec<Effect> {
        let mut effects = Vec::new();
        // An app that says how long is told when that is over. The others can still get an answer from the list.
        if notice.transient || notice.timeout > 0 {
            effects.extend(closed(&notice, Reason::Expired));
            if notice.transient {
                return effects;
            }
            notice.let_go();
        }
        self.keep(notice, new, &mut effects);
        effects.push(Effect::Missed);
        effects
    }

    fn keep(&mut self, notice: Notice, new: bool, effects: &mut Vec<Effect>) {
        self.missed.push(Kept { notice, new });
        if self.missed.len() > MOST_MISSED {
            let old = self.missed.remove(0);
            effects.extend(closed(&old.notice, Reason::Expired));
        }
    }

    /// When something is due next. Until then nothing needs to wake up.
    pub fn due(&self) -> Option<Instant> {
        if self.held.is_some() {
            return None;
        }
        self.on_screen()?.until
    }

    /// Takes away what has been shown for long enough.
    pub fn tick(&mut self, now: Instant) -> Vec<Effect> {
        if self.held.is_some() {
            return Vec::new();
        }
        let over = |shown: &mut Shown| shown.until.is_some_and(|until| until <= now);
        let gone: Vec<Shown> = self.shown.extract_if(.., over).collect();
        let effects = gone
            .into_iter()
            .flat_map(|shown| self.leaves(shown.notice, shown.new))
            .collect();
        self.go_on(now);
        effects
    }

    /// The pointer came or went. While it is there, nothing goes away.
    pub fn hover(&mut self, on: bool, now: Instant) {
        match (self.held, on) {
            (None, true) => self.held = Some(now),
            (Some(since), false) => {
                self.held = None;
                let paused = now.saturating_duration_since(since);
                for until in self.shown.iter_mut().filter_map(|s| s.until.as_mut()) {
                    *until = (*until + paused).max(now + AFTER_HOVER);
                }
                self.go_on(now);
            }
            _ => {}
        }
    }

    /// Nothing shows while the session is locked. What was on the screen waits in the list.
    pub fn lock(&mut self, locked: bool) -> Vec<Effect> {
        self.locked = locked;
        if !locked {
            return Vec::new();
        }
        self.held = None;
        let all = std::mem::take(&mut self.shown);
        all.into_iter()
            .flat_map(|shown| self.leaves(shown.notice, shown.new))
            .collect()
    }

    fn take_shown(&mut self, id: u32) -> Option<Notice> {
        let at = self.shown.iter().position(|s| s.notice.id == id)?;
        let notice = self.shown.remove(at).notice;
        if self.now == Some(id) {
            // Nothing says that the pointer has left a window that is gone.
            self.held = None;
        }
        Some(notice)
    }

    fn take_missed(&mut self, id: u32) -> Option<Notice> {
        let at = self.missed.iter().position(|m| m.notice.id == id)?;
        Some(self.missed.remove(at).notice)
    }

    /// The owner closes it.
    pub fn dismiss(&mut self, id: u32) -> Vec<Effect> {
        self.take_shown(id)
            .and_then(|notice| closed(&notice, Reason::Dismissed))
            .into_iter()
            .collect()
    }

    /// An app closes its own, wherever it is: the message was read on another computer, for example.
    pub fn close(&mut self, id: u32) -> Vec<Effect> {
        if let Some(notice) = self.take_shown(id) {
            return closed(&notice, Reason::Closed).into_iter().collect();
        }
        match self.take_missed(id) {
            Some(notice) => closed(&notice, Reason::Closed)
                .into_iter()
                .chain([Effect::Missed])
                .collect(),
            None => Vec::new(),
        }
    }

    /// The owner is reading it, so it stays until someone closes it.
    pub fn hold(&mut self, id: u32) {
        if let Some(shown) = self.shown.iter_mut().find(|s| s.notice.id == id) {
            shown.until = None;
            shown.held_open = true;
        }
    }

    /// The owner chose a button, or clicked on the notification itself: then `key` is empty.
    pub fn choose(&mut self, id: u32, key: &str) -> Vec<Effect> {
        let Some(shown) = self.shown.iter_mut().find(|s| s.notice.id == id) else {
            return Vec::new();
        };
        shown.new = false;
        let mut effects = answer(&mut shown.notice, key);
        if shown.notice.resident && effects.iter().any(|e| matches!(e, Effect::Chosen { .. })) {
            effects.push(Effect::Missed);
        } else if let Some(notice) = self.take_shown(id)
            && !notice.transient
        {
            // The desk also tells the taskbar whenever a balloon leaves the screen.
            self.keep(notice, false, &mut effects);
        }
        effects
    }

    /// Opening a notification leaves it in place. Only its live actions may be gone afterwards.
    pub fn answer(&mut self, id: u32, key: &str) -> Option<Vec<Effect>> {
        if self.shown.iter().any(|shown| shown.notice.id == id) {
            return Some(self.choose(id, key));
        }
        let kept = self.missed.iter_mut().find(|m| m.notice.id == id)?;
        kept.new = false;
        let mut effects = answer(&mut kept.notice, key);
        effects.push(Effect::Missed);
        Some(effects)
    }

    /// Takes some off the list. Those that are still on the screen close.
    pub fn forget(&mut self, ids: &[u32]) -> Vec<Effect> {
        let closed_now: Vec<Effect> = ids.iter().flat_map(|id| self.dismiss(*id)).collect();
        let gone: Vec<Kept> = self
            .missed
            .extract_if(.., |m| ids.contains(&m.notice.id))
            .collect();
        if gone.is_empty() {
            return closed_now;
        }
        let gone = gone
            .iter()
            .filter_map(|kept| closed(&kept.notice, Reason::Dismissed));
        closed_now
            .into_iter()
            .chain(gone)
            .chain([Effect::Missed])
            .collect()
    }

    /// Older taskbars mark the whole list as read.
    pub fn seen(&mut self) -> Vec<Effect> {
        let ids: Vec<_> = self
            .missed
            .iter()
            .map(|m| m.notice.id)
            .chain(self.shown.iter().map(|s| s.notice.id))
            .collect();
        self.mark_read(&ids)
    }

    /// A new arrival between the click and the call stays unread.
    pub fn mark_read(&mut self, ids: &[u32]) -> Vec<Effect> {
        let mut any = false;
        for (id, new) in self
            .missed
            .iter_mut()
            .map(|m| (m.notice.id, &mut m.new))
            .chain(self.shown.iter_mut().map(|s| (s.notice.id, &mut s.new)))
        {
            if *new && ids.contains(&id) {
                *new = false;
                any = true;
            }
        }
        if any {
            vec![Effect::Missed]
        } else {
            Vec::new()
        }
    }

    /// An app has left the bus. Its notifications stay, but nothing of it can answer any more.
    pub fn left(&mut self, sender: &str) -> Vec<Effect> {
        let shown = self.shown.iter_mut().map(|s| &mut s.notice);
        let missed = self.missed.iter_mut().map(|m| &mut m.notice);
        let mut changed = false;
        for notice in shown.chain(missed) {
            if notice.sender == sender {
                notice.let_go();
                changed |= self.now != Some(notice.id);
            }
        }
        if changed {
            vec![Effect::Missed]
        } else {
            Vec::new()
        }
    }

    /// Everyone who may still get an answer.
    pub fn senders(&self) -> Vec<String> {
        let mut all: Vec<String> = self
            .shown
            .iter()
            .map(|shown| &shown.notice)
            .chain(self.missed.iter().map(|m| &m.notice))
            .map(|notice| notice.sender.clone())
            .filter(|sender| !sender.is_empty())
            .collect();
        all.sort();
        all.dedup();
        all
    }

    /// All of them for the taskbar, the newest first. Those on the screen and on their way there come before the missed ones.
    pub fn missed(&self) -> Vec<Missed> {
        let one = |notice: &Notice, new: bool, shown: bool| Missed {
            id: notice.id,
            app: notice.app.clone(),
            entry: notice.entry.clone(),
            title: notice.title.clone(),
            text: markup::plain(&notice.text),
            time: notice.time.clone(),
            urgent: notice.urgency == Urgency::Critical,
            new,
            opens: notice.opens(),
            buttons: notice
                .buttons
                .iter()
                .map(|button| MissedButton {
                    key: button.key.clone(),
                    text: button.text.clone(),
                })
                .collect(),
            shown,
        };
        let shown = self.shown.iter().rev();
        let missed = self.missed.iter().rev();
        shown
            .map(|shown| one(&shown.notice, shown.new, true))
            .chain(missed.map(|kept| one(&kept.notice, kept.new, false)))
            .collect()
    }

    /// What survives a restart.
    pub fn save(&self) -> Saved {
        let one = |notice: &Notice, shown: bool, new: bool| SavedNotice {
            id: notice.id,
            sender: notice.sender.clone(),
            app: notice.app.clone(),
            entry: notice.entry.clone(),
            address: notice.address.clone(),
            title: notice.title.clone(),
            text: markup::plain(&notice.text),
            buttons: notice.buttons.clone(),
            default: notice.default,
            urgency: notice.urgency,
            transient: notice.transient,
            resident: notice.resident,
            timeout: notice.timeout,
            time: notice.time.clone(),
            shown,
            new,
        };
        Saved {
            last: self.last,
            notices: (self.missed.iter().map(|m| one(&m.notice, false, m.new)))
                .chain(self.shown.iter().map(|s| one(&s.notice, true, s.new)))
                .collect(),
        }
    }

    /// `picture` finds the one of an app by its `entry`, because pictures aren't saved.
    pub fn restore(
        saved: Saved,
        now: Instant,
        picture: impl Fn(Option<&str>) -> Picture,
    ) -> Notices {
        let mut notices = Notices {
            last: saved.last,
            ..Notices::default()
        };
        for saved in saved.notices.into_iter().filter(|saved| saved.id != 0) {
            let picture = picture(saved.entry.as_deref());
            let icon = match &picture {
                Picture::Icon(icon) => Some(icon.clone()),
                Picture::Pixels(_) => None,
            };
            let (app, app_icon) = source(saved.app, saved.entry.as_deref(), icon);
            let notice = Notice {
                picture,
                id: saved.id,
                sender: saved.sender,
                app,
                app_icon,
                entry: saved.entry,
                address: saved.address,
                title: saved.title,
                text: vec![Span {
                    text: saved.text,
                    ..Span::default()
                }],
                // Whoever can write to that file could put any words beside this one.
                buttons: (saved.buttons.into_iter())
                    .filter(|button| button.key != ALLOW)
                    .collect(),
                allows: Vec::new(),
                is_fresh: false,
                default: saved.default,
                urgency: saved.urgency,
                transient: saved.transient,
                resident: saved.resident,
                timeout: saved.timeout,
                time: saved.time,
            };
            if saved.shown && notices.shown.len() < MOST_SHOWN {
                notices.shown.push(Shown {
                    new: saved.new,
                    ..Shown::new(notice)
                });
            } else if notices.missed.len() < MOST_MISSED {
                notices.missed.push(Kept {
                    notice,
                    new: saved.new,
                });
            }
        }
        notices.go_on(now);
        notices
    }
}

fn closed(notice: &Notice, reason: Reason) -> Option<Effect> {
    (!notice.sender.is_empty()).then(|| Effect::Closed {
        sender: notice.sender.clone(),
        id: notice.id,
        reason,
    })
}

/// What a choice leads to.
fn answer(notice: &mut Notice, key: &str) -> Vec<Effect> {
    let known = match key {
        "" | "default" => notice.default,
        key => notice.buttons.iter().any(|button| button.key == key),
    };
    let key = if key.is_empty() { "default" } else { key };
    if key == ALLOW && known && !notice.allows.is_empty() {
        // Once is enough.
        notice.buttons.retain(|button| button.key != ALLOW);
        return vec![Effect::AllowStart(std::mem::take(&mut notice.allows))];
    }
    let first = if let Some(number) = refused::number_in(key).filter(|_| known) {
        // Once is enough.
        notice.buttons.retain(|button| button.key != key);
        Some(Effect::AllowFile(number))
    } else if let Some(app) = app_of(key).filter(|_| known) {
        Some(Effect::Open {
            app,
            files: vec![key.to_owned()],
        })
    } else if known {
        Some(Effect::Chosen {
            sender: notice.sender.clone(),
            id: notice.id,
            key: key.to_owned(),
        })
    } else {
        let address = notice.address.as_deref();
        let led = address.and_then(|address| Some((app_of(address)?, vec![address.into()])));
        // The app itself is the best answer for one that says nothing more.
        let app = || Some((notice.entry.clone()?, Vec::new()));
        led.or_else(app)
            .map(|(app, files)| Effect::Open { app, files })
    };
    let mut effects: Vec<_> = first.into_iter().collect();
    if !(notice.resident && matches!(effects.first(), Some(Effect::Chosen { .. }))) {
        effects.extend(closed(notice, Reason::Dismissed));
        notice.let_go();
    }
    effects
}

/// Also of the key of a button. One like that leads there by itself, without the program that sent it.
///
/// `explorer` for `doma:explorer/show/~/Downloads/notes.txt`.
fn app_of(address: &str) -> Option<String> {
    let (app, _) = address.strip_prefix("doma:")?.split_once('/')?;
    let is_name = !app.is_empty() && app.chars().all(|c| c.is_ascii_lowercase() || c == '-');
    is_name.then(|| app.to_owned())
}

/// Even without a desktop file, some rooms have a name and a drawing we know.
/// Keep unknown IDs whole: another app can have the same last word.
fn source(name: String, entry: Option<&str>, icon: Option<Icon>) -> (String, Option<Icon>) {
    let icon = icon.filter(|icon| !matches!(icon, Icon::Look(id) if id == "app"));
    let id = entry.unwrap_or(&name);
    if icon.is_none() || id == name {
        match id.strip_prefix("flathub.").unwrap_or(id) {
            "org.telegram.desktop" => return ("Telegram".into(), Some(Icon::look("telegram"))),
            "org.mozilla.firefox" => return ("Firefox".into(), Some(Icon::look("firefox"))),
            "com.onepassword.OnePassword" => return ("1Password".into(), icon),
            _ => {}
        }
    }
    let icon = icon.or_else(|| {
        let short = name.to_lowercase();
        doma_look::icon_names()
            .find(|id| *id == short && *id != "app")
            .map(Icon::look)
    });
    (name, icon)
}

/// Cuts everything to a size that fits, and leaves out what isn't text.
fn check(asked: Asked, id: u32, time: String) -> Notice {
    let (mut app, app_icon) = source(
        plain(&asked.app, 60),
        asked.entry.as_deref(),
        asked.app_icon,
    );
    let mut title = plain(&asked.title, 200);
    if app.is_empty() {
        app = "App".into();
    }
    if title.is_empty() {
        title = app.clone();
    }
    let default = asked.actions.iter().any(|(key, _)| key == "default");
    let buttons = asked
        .actions
        .into_iter()
        .filter(|(key, _)| key != "default")
        .map(|(key, text)| Button {
            key,
            text: plain(&text, 40),
        })
        .filter(|button| !button.text.is_empty())
        .take(MOST_BUTTONS)
        .collect();
    let entry = asked
        .entry
        .map(|entry| plain(&entry, 200))
        .filter(|entry| !entry.is_empty() && !entry.contains('/'));
    Notice {
        id,
        sender: asked.sender,
        app,
        app_icon,
        title,
        text: markup::read(&asked.text),
        buttons,
        default,
        urgency: asked.urgency,
        transient: asked.transient,
        resident: asked.resident,
        picture: asked
            .picture
            .unwrap_or_else(|| Picture::Icon(Icon::look("app"))),
        entry,
        address: asked
            .address
            .filter(|address| address.len() <= 5000 && app_of(address).is_some()),
        allows: asked.allows,
        is_fresh: false,
        timeout: asked.timeout,
        time,
    }
}

/// The part of the saved state that belongs to notifications. Whatever is missing has a default, and what a newer version
/// added is ignored.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Saved {
    last: u32,
    notices: Vec<SavedNotice>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
struct SavedNotice {
    id: u32,
    sender: String,
    app: String,
    entry: Option<String>,
    address: Option<String>,
    title: String,
    text: String,
    buttons: Vec<Button>,
    default: bool,
    urgency: Urgency,
    transient: bool,
    resident: bool,
    timeout: i32,
    time: String,
    shown: bool,
    new: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_one_is_heard_unless_the_app_wants_something_else() {
        let heard = |change: &dyn Fn(&mut Asked)| {
            let mut notices = Notices::default();
            let mut asked = asked("Mail");
            change(&mut asked);
            let (_, effects) = notices.notify(asked, Instant::now(), String::new());
            effects.contains(&Effect::Sound)
        };
        assert!(heard(&|_| ()));
        assert!(heard(&|asked| asked.urgency = Urgency::Critical));
        assert!(!heard(&|asked| asked.silent = true));
        assert!(!heard(&|asked| asked.urgency = Urgency::Low));
        // Only the words are different.
        assert!(!heard(&|asked| asked.replaces = 3));
        let mut locked = Notices::default();
        locked.lock(true);
        let (_, effects) = locked.notify(asked("Mail"), Instant::now(), String::new());
        assert!(!effects.contains(&Effect::Sound));
    }

    const TIME: &str = "2026-12-24T14:05:00+01:00";

    fn asked(title: &str) -> Asked {
        Asked {
            sender: ":1.5".into(),
            app: "Thunderbird".into(),
            title: title.into(),
            timeout: -1,
            ..Asked::default()
        }
    }

    fn open(app: &str, files: &[&str]) -> Effect {
        Effect::Open {
            app: app.into(),
            files: files.iter().map(|file| (*file).to_owned()).collect(),
        }
    }

    fn with_actions(title: &str) -> Asked {
        Asked {
            actions: vec![
                ("default".into(), "Open".into()),
                ("reply".into(), "Reply".into()),
            ],
            ..asked(title)
        }
    }

    fn any(_: Option<&str>) -> Picture {
        Picture::Icon(Icon::look("app"))
    }

    struct Desk {
        notices: Notices,
        now: Instant,
    }

    impl Desk {
        fn new() -> Desk {
            Desk {
                notices: Notices::default(),
                now: Instant::now(),
            }
        }

        fn notify(&mut self, asked: Asked) -> u32 {
            self.notices.notify(asked, self.now, TIME.into()).0
        }

        fn after(&mut self, seconds: u64) -> Vec<Effect> {
            self.now += Duration::from_secs(seconds);
            self.notices.tick(self.now)
        }

        /// The one on the screen.
        fn title(&mut self) -> String {
            self.notices.go_on(self.now);
            let shown = self.notices.shown();
            shown.map(|n| n.title.clone()).unwrap_or_default()
        }

        fn missed(&self) -> Vec<String> {
            let missed = self.notices.missed().into_iter().filter(|m| !m.shown);
            missed.map(|m| m.title).collect()
        }
    }

    fn over(id: u32, reason: Reason) -> Effect {
        Effect::Closed {
            sender: ":1.5".into(),
            id,
            reason,
        }
    }

    fn chosen(id: u32, key: &str) -> Effect {
        Effect::Chosen {
            sender: ":1.5".into(),
            id,
            key: key.into(),
        }
    }

    #[test]
    fn notification_center_keeps_the_text_after_an_answer_but_releases_the_app() {
        let mut desk = Desk::new();
        let id = desk.notify(with_actions("Mail from Ben"));
        assert_eq!(id, 1);
        assert_eq!(desk.notices.due(), Some(desk.now + Duration::from_secs(7)));
        assert!(desk.after(6).is_empty());
        assert_eq!(
            desk.after(1),
            [Effect::Missed],
            "its app can still get an answer"
        );
        assert!(desk.notices.is_quiet());
        assert_eq!(desk.notices.due(), None, "nothing wakes up any more");
        assert_eq!(desk.missed(), ["Mail from Ben"]);
        assert_eq!(
            desk.notices.answer(id, "").unwrap(),
            [
                chosen(1, "default"),
                over(1, Reason::Dismissed),
                Effect::Missed
            ]
        );
        let history = desk.notices.missed();
        assert!(!history[0].new && !history[0].opens && history[0].buttons.is_empty());
        assert_eq!(desk.notices.answer(id, ""), Some(vec![Effect::Missed]));
        assert_eq!(desk.notices.forget(&[id]), [Effect::Missed]);
        assert_eq!(desk.notices.answer(id, ""), None);
    }

    #[test]
    fn notification_center_read_state_survives_timeout_and_restart() {
        let mut desk = Desk::new();
        let first = desk.notify(Asked {
            timeout: 50,
            ..with_actions("First")
        });
        let next = desk.notify(with_actions("Second"));
        assert_eq!(desk.notices.mark_read(&[first]), [Effect::Missed]);
        assert!(desk.notices.mark_read(&[first]).is_empty());
        desk.notices = Notices::restore(desk.notices.save(), desk.now, any);
        assert_eq!(
            desk.after(1),
            [over(first, Reason::Expired), Effect::Missed]
        );
        let list = desk.notices.missed();
        assert!(list[0].new && !list[1].new && !list[1].opens);
        assert_eq!(
            desk.notices.answer(next, "").unwrap(),
            [chosen(next, "default"), over(next, Reason::Dismissed)]
        );
        assert_eq!(desk.missed(), ["Second", "First"]);
        assert!(desk.notices.missed().iter().all(|m| !m.new && !m.opens));
        let transient = desk.notify(Asked {
            transient: true,
            ..with_actions("Temporary")
        });
        desk.notices.choose(transient, "");
        assert_eq!(desk.missed(), ["Second", "First"]);
    }

    #[test]
    fn they_come_one_after_the_other() {
        let mut desk = Desk::new();
        for (title, urgency) in [("critical", 2), ("low", 0), ("normal", 1), ("odd", 77)] {
            desk.notify(Asked {
                urgency: Urgency::from_byte(urgency),
                ..asked(title)
            });
        }
        assert_eq!(
            desk.title(),
            "low",
            "one that waits for the owner makes room"
        );
        assert!(desk.notices.missed().iter().all(|missed| missed.shown));
        desk.after(4);
        assert_eq!(desk.title(), "normal");
        assert!(desk.after(6).is_empty(), "each has its whole time");
        desk.after(1);
        assert_eq!(desk.title(), "odd");
        desk.after(7);
        assert_eq!(desk.title(), "critical", "and then it comes back");
        assert_eq!(desk.notices.due(), None);
        desk.after(100_000);
        assert_eq!(desk.title(), "critical", "for as long as it takes");
        assert_eq!(desk.missed(), ["odd", "normal", "low"]);
    }

    #[test]
    fn an_app_can_say_how_long_and_is_told_when_it_is_over() {
        let mut desk = Desk::new();
        let id = desk.notify(Asked {
            timeout: 2000,
            ..with_actions("Two seconds")
        });
        desk.notify(Asked {
            timeout: 0,
            ..asked("For ever")
        });
        assert_eq!(desk.after(2), [over(id, Reason::Expired), Effect::Missed]);
        assert_eq!(desk.title(), "For ever");
        assert!(
            !desk.notices.missed()[1].opens,
            "its app has been told that it is over"
        );
        assert_eq!(desk.notices.answer(id, "").unwrap(), [Effect::Missed]);
    }

    #[test]
    fn one_that_means_nothing_later_is_not_kept() {
        let mut desk = Desk::new();
        let id = desk.notify(Asked {
            transient: true,
            ..asked("Next song")
        });
        assert_eq!(desk.after(10), [over(id, Reason::Expired)]);
        assert!(desk.missed().is_empty());
    }

    #[test]
    fn a_new_one_takes_the_place_of_the_old() {
        let mut desk = Desk::new();
        let first = desk.notify(asked("Copying, 10%"));
        desk.notify(asked("Other"));
        desk.after(5);
        let again = desk.notify(Asked {
            replaces: first,
            ..asked("Copying, 90%")
        });
        assert_eq!(again, first);
        assert_eq!(desk.title(), "Copying, 90%");
        desk.after(6);
        assert_eq!(desk.title(), "Copying, 90%", "its time began again");
        desk.after(1);
        assert_eq!(desk.title(), "Other");
        desk.after(10);
        assert_eq!(desk.missed(), ["Other", "Copying, 90%"]);

        // Once more, from the list back to the screen.
        let (_, effects) = desk.notices.notify(
            Asked {
                replaces: first,
                ..asked("Copied")
            },
            desk.now,
            TIME.into(),
        );
        assert_eq!(effects, [Effect::Missed]);
        assert_eq!(desk.title(), "Copied");
        assert_eq!(desk.missed(), ["Other"]);
    }

    #[test]
    fn numbers_are_never_given_twice() {
        let mut desk = Desk::new();
        let odd = desk.notify(Asked {
            replaces: 2,
            ..asked("With a number of its own")
        });
        assert_eq!(odd, 2);
        assert_eq!(desk.notify(asked("a")), 1);
        assert_eq!(desk.notify(asked("b")), 3);
        desk.notices.last = u32::MAX;
        assert_eq!(
            desk.notify(asked("c")),
            4,
            "0 means none, and 1 to 3 are in use"
        );
    }

    #[test]
    fn many_at_once_do_not_take_forever() {
        let mut desk = Desk::new();
        desk.notify(Asked {
            urgency: Urgency::Critical,
            ..asked("critical")
        });
        for number in 0..200 {
            desk.notify(asked(&format!("{number}")));
        }
        assert_eq!(desk.title(), "0", "it isn't taken from anybody's eyes");
        let waits = |m: &&Missed| m.shown;
        assert_eq!(
            desk.notices.missed().iter().filter(waits).count(),
            MOST_SHOWN
        );
        assert_eq!(desk.missed().len(), MOST_MISSED);
        assert_eq!(desk.missed()[0], "196", "the newest first");
        desk.after(7);
        assert_eq!(desk.title(), "197");
    }

    #[test]
    fn nothing_goes_away_under_the_pointer() {
        let mut desk = Desk::new();
        desk.notify(asked("a"));
        desk.after(5);
        desk.notices.hover(true, desk.now);
        assert_eq!(desk.notices.due(), None);
        desk.after(60);
        desk.notify(asked("b"));
        assert_eq!(desk.title(), "a");
        desk.notices.hover(false, desk.now);
        assert_eq!(desk.notices.due(), Some(desk.now + Duration::from_secs(2)));
        desk.after(2);
        assert_eq!(desk.title(), "b");
    }

    #[test]
    fn one_that_was_closed_under_the_pointer_does_not_hold_the_next() {
        let mut desk = Desk::new();
        let id = desk.notify(asked("a"));
        desk.notify(asked("b"));
        desk.notices.hover(true, desk.now);
        assert_eq!(desk.notices.dismiss(id), [over(id, Reason::Dismissed)]);
        assert_eq!(desk.title(), "b");
        assert!(desk.notices.due().is_some());
    }

    #[test]
    fn notification_center_keeps_durable_links_but_not_dismissed_balloons() {
        let mut desk = Desk::new();
        let id = desk.notify(with_actions("a"));
        assert_eq!(
            desk.notices.choose(id, "reply"),
            [chosen(id, "reply"), over(id, Reason::Dismissed)]
        );
        assert!(desk.notices.choose(id, "reply").is_empty(), "it is gone");

        let id = desk.notify(with_actions("b"));
        assert_eq!(
            desk.notices.choose(id, "no such button"),
            [over(id, Reason::Dismissed)]
        );
        let id = desk.notify(Asked {
            entry: Some("thunderbird".into()),
            ..asked("c")
        });
        assert_eq!(
            desk.notices.choose(id, ""),
            [open("thunderbird", &[]), over(id, Reason::Dismissed)],
            "without anything better, the app itself"
        );
        let address = "doma:explorer/show/~/Downloads/a b.txt";
        for (address, leads) in [
            (address, Some(open("explorer", &[address]))),
            ("https://example.org/", None),
            ("doma:../bash/x", None),
        ] {
            let id = desk.notify(Asked {
                address: Some(address.into()),
                ..asked("e")
            });
            assert_eq!(desk.notices.shown().unwrap().opens(), leads.is_some());
            // Whoever sent it may be gone.
            desk.notices.left(":1.5");
            assert_eq!(desk.notices.choose(id, ""), Vec::from_iter(leads));
        }
        // A button can lead somewhere, too, and also from the list of those that were missed.
        let button = "doma:paint/mark/~/Pictures/a b.png";
        for is_missed in [false, true] {
            let id = desk.notify(Asked {
                actions: vec![
                    (button.into(), "Edit".into()),
                    ("reply".into(), "Reply".into()),
                ],
                ..asked("f")
            });
            desk.notices.left(":1.5");
            if is_missed {
                desk.notices.lock(true);
                desk.notices.lock(false);
            }
            let led = desk.notices.answer(id, button).unwrap();
            assert_eq!(led[0], open("paint", &[button]));
        }
        let id = desk.notify(asked("d"));
        assert_eq!(desk.notices.dismiss(id), [over(id, Reason::Dismissed)]);
        assert!(desk.missed().iter().all(|title| title != "d"));
        let history = desk.notices.missed();
        let actions: Vec<_> = history.iter().filter(|m| m.title == "f").collect();
        assert_eq!(actions.len(), 2);
        assert!(actions.iter().all(|m| !m.new && m.buttons.len() == 1));
    }

    #[test]
    fn only_domas_own_balloon_can_let_something_start() {
        let button = |allows: Vec<String>| Asked {
            actions: vec![(ALLOW.into(), "Allow".into())],
            allows,
            ..with_actions("Something wanted to start by itself")
        };
        let mut desk = Desk::new();
        // Somebody else's button with this name is a button of theirs.
        let id = desk.notify(button(Vec::new()));
        let effects = desk.notices.choose(id, ALLOW);
        assert!(matches!(&effects[0], Effect::Chosen { sender, .. } if sender == ":1.5"));

        // Whoever has sent the real one is gone at once, and its button stays, also on the list.
        let id = desk.notify(button(vec!["a".into(), "b".into()]));
        desk.notices.left(":1.5");
        desk.after(3600);
        let all = desk.notices.missed();
        assert_eq!(
            all.iter().find(|one| one.id == id).unwrap().buttons.len(),
            1
        );
        let saved = desk.notices.save();
        let effects = desk.notices.answer(id, ALLOW).unwrap();
        assert_eq!(effects[0], Effect::AllowStart(vec!["a".into(), "b".into()]));
        let again = desk.notices.answer(id, ALLOW).unwrap();
        assert!(
            !again
                .iter()
                .any(|effect| matches!(effect, Effect::AllowStart(_)))
        );

        // Any program can write to the file with the saved ones.
        let restored = Notices::restore(saved, Instant::now(), any);
        assert!(restored.missed().iter().all(|one| one.buttons.is_empty()));
    }

    #[test]
    fn notification_center_keeps_resident_actions_until_dismissed() {
        let mut desk = Desk::new();
        let id = desk.notify(Asked {
            resident: true,
            ..with_actions("Player")
        });
        assert_eq!(
            desk.notices.choose(id, "reply"),
            [chosen(id, "reply"), Effect::Missed]
        );
        assert_eq!(desk.title(), "Player");
        desk.after(10);
        assert_eq!(
            desk.notices.answer(id, "reply").unwrap(),
            [chosen(id, "reply"), Effect::Missed]
        );
        assert_eq!(
            desk.notices.forget(&[id]),
            [over(id, Reason::Dismissed), Effect::Missed]
        );
    }

    #[test]
    fn while_locked_nothing_shows_and_nothing_is_lost() {
        let mut desk = Desk::new();
        desk.notify(asked("before"));
        assert_eq!(desk.notices.lock(true), [Effect::Missed]);
        desk.notify(asked("meanwhile"));
        desk.notify(Asked {
            transient: true,
            ..asked("song")
        });
        assert_eq!(desk.title(), "");
        assert_eq!(desk.missed(), ["meanwhile", "before"]);
        assert!(desk.notices.lock(false).is_empty());
        desk.notify(asked("after"));
        assert_eq!(desk.title(), "after");
    }

    #[test]
    fn an_app_can_take_back_what_was_missed() {
        let mut desk = Desk::new();
        let id = desk.notify(asked("a"));
        desk.after(10);
        assert_eq!(
            desk.notices.close(id),
            [over(id, Reason::Closed), Effect::Missed]
        );
        assert!(desk.missed().is_empty());
        assert!(desk.notices.close(id).is_empty());
        let id = desk.notify(asked("b"));
        assert_eq!(desk.notices.close(id), [over(id, Reason::Closed)]);
    }

    #[test]
    fn an_app_that_quits_leaves_its_words_but_no_buttons() {
        let mut desk = Desk::new();
        let id = desk.notify(Asked {
            entry: Some("chat".into()),
            ..with_actions("a")
        });
        assert_eq!(desk.notices.senders(), [":1.5"]);
        assert!(desk.notices.left(":1.9").is_empty());
        desk.notices.left(":1.5");
        assert!(desk.notices.senders().is_empty());
        assert!(desk.notices.shown().unwrap().buttons.is_empty());
        assert_eq!(desk.notices.choose(id, ""), [open("chat", &[])]);
    }

    #[test]
    fn the_list_is_read_and_emptied() {
        let mut desk = Desk::new();
        for title in ["a", "b", "c"] {
            desk.notify(asked(title));
        }
        for _ in 0..3 {
            desk.after(10);
        }
        assert!(desk.notices.missed().iter().all(|m| m.new));
        assert_eq!(desk.notices.seen(), [Effect::Missed]);
        assert!(desk.notices.seen().is_empty());
        assert!(desk.notices.missed().iter().all(|m| !m.new));
        assert_eq!(
            desk.notices.forget(&[1, 3, 99]),
            [
                over(1, Reason::Dismissed),
                over(3, Reason::Dismissed),
                Effect::Missed
            ]
        );
        assert_eq!(desk.missed(), ["b"]);
        assert!(desk.notices.forget(&[1]).is_empty());
    }

    #[test]
    fn everything_is_there_after_a_restart() {
        let mut desk = Desk::new();
        desk.notify(with_actions("missed"));
        desk.after(10);
        desk.notices.seen();
        desk.notify(with_actions("shown"));
        let text = serde_json::to_string(&desk.notices.save()).unwrap();
        let mut again = Notices::restore(serde_json::from_str(&text).unwrap(), desk.now, any);
        assert_eq!(again.missed(), desk.notices.missed());
        assert_eq!(again.shown().unwrap().title, "shown");
        assert!(again.due().is_some());
        assert_eq!(again.notify(asked("next"), desk.now, TIME.into()).0, 3);
        assert_eq!(again.answer(1, "reply").unwrap()[0], chosen(1, "reply"));

        // From another version, or broken.
        let odd: Saved =
            serde_json::from_str(r#"{"notices":[{"id":7,"more":1},{}],"x":{}}"#).unwrap();
        assert_eq!(Notices::restore(odd, desk.now, any).missed().len(), 1);
    }

    #[test]
    fn only_known_app_ids_turn_into_short_names() {
        for (id, name, icon) in [
            ("org.telegram.desktop", "Telegram", Some("telegram")),
            ("flathub.org.telegram.desktop", "Telegram", Some("telegram")),
            ("org.mozilla.firefox", "Firefox", Some("firefox")),
            ("com.onepassword.OnePassword", "1Password", None),
            (
                "unrelated.telegram.desktop",
                "unrelated.telegram.desktop",
                None,
            ),
        ] {
            assert_eq!(
                source(id.into(), None, None),
                (name.into(), icon.map(Icon::look))
            );
        }
    }

    #[test]
    fn whatever_an_app_sends_is_cut_to_size() {
        let mut desk = Desk::new();
        desk.notify(Asked {
            app: "\n".into(),
            title: "x".repeat(10_000),
            text: "<b>y</b>".repeat(10_000),
            entry: Some("../../etc".into()),
            actions: (0..50)
                .map(|n| (n.to_string(), format!("Button {n}")))
                .collect(),
            timeout: i32::MAX,
            ..Asked::default()
        });
        let notice = desk.notices.shown().unwrap();
        assert_eq!(notice.app, "App");
        assert!(notice.title.chars().count() <= 201);
        assert_eq!(notice.text.len(), 1);
        assert_eq!(notice.buttons.len(), MOST_BUTTONS);
        assert_eq!(notice.entry, None);
        assert_eq!(desk.notices.due(), Some(desk.now + LONGEST));
    }
}
