//! Which notifications are on the screen, which ones were missed, and what a click on one leads to. Nothing here draws, waits or
//! talks to anyone: time is passed in, and what has to happen elsewhere comes back as [`Effect`]s.

use crate::markup::{self, Span};
use doma_bus::types::{Missed, MissedButton};
use doma_taskbar::model::apps::Icon;
use doma_taskbar::model::plain;
use doma_taskbar::model::tray::Picture;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// More would cover the desktop. An older one goes to the missed ones to make room.
const MOST_SHOWN: usize = 4;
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
    /// Its short name or the ID of its desktop file.
    pub entry: Option<String>,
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
    pub entry: Option<String>,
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
    timeout: i32,
    /// When it came, RFC 3339.
    pub time: String,
}

impl Notice {
    /// A click on it leads somewhere.
    pub fn opens(&self) -> bool {
        self.default || self.entry.is_some()
    }

    /// Its app is gone, or was told that this is over. Nobody hears a button any more.
    fn let_go(&mut self) {
        self.buttons.clear();
        self.default = false;
        self.sender.clear();
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Shown {
    notice: Notice,
    /// `None`: until someone closes it.
    until: Option<Instant>,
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
    /// Shows the app that a notification came from.
    Open(String),
    /// The list of missed ones is different.
    Missed,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Notices {
    /// The oldest first.
    shown: Vec<Shown>,
    /// The oldest first.
    missed: Vec<Kept>,
    last: u32,
    locked: bool,
    /// The pointer is on them since then, so nothing goes away.
    held: Option<Instant>,
}

impl Notices {
    /// What is on the screen, from the top down. New ones come at the bottom, so that nothing moves away under the pointer.
    pub fn shown(&self) -> impl Iterator<Item = &Notice> {
        self.shown.iter().map(|shown| &shown.notice)
    }

    /// Nothing is on the screen.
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
        let notice = check(asked, id, time);
        if self.take_missed(id).is_some() {
            effects.push(Effect::Missed);
        }
        let until = self.until(&notice, now);
        if self.locked {
            self.shown.retain(|shown| shown.notice.id != id);
            effects.extend(self.leaves(notice));
        } else if let Some(shown) = self.shown.iter_mut().find(|s| s.notice.id == id) {
            // It stays where it is, and its time begins again.
            *shown = Shown { notice, until };
        } else {
            if self.shown.len() >= MOST_SHOWN {
                let at = self
                    .shown
                    .iter()
                    .position(|s| s.notice.urgency != Urgency::Critical)
                    .unwrap_or(0);
                let old = self.shown.remove(at);
                effects.extend(self.leaves(old.notice));
            }
            self.shown.push(Shown { notice, until });
        }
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

    fn until(&self, notice: &Notice, now: Instant) -> Option<Instant> {
        let time = match u64::try_from(notice.timeout) {
            Ok(0) => None,
            Ok(ms) => Some(Duration::from_millis(ms).min(LONGEST)),
            Err(_) => notice.urgency.time(),
        };
        time.map(|time| now + time)
    }

    /// One goes from the screen without an answer.
    fn leaves(&mut self, mut notice: Notice) -> Vec<Effect> {
        let mut effects = Vec::new();
        // An app that says how long is told when that is over. The others can still get an answer from the list.
        if notice.transient || notice.timeout > 0 {
            effects.extend(closed(&notice, Reason::Expired));
            if notice.transient {
                return effects;
            }
            notice.let_go();
        }
        self.missed.push(Kept { notice, new: true });
        if self.missed.len() > MOST_MISSED {
            let old = self.missed.remove(0);
            effects.extend(closed(&old.notice, Reason::Expired));
        }
        effects.push(Effect::Missed);
        effects
    }

    /// When something is due next. Until then nothing needs to wake up.
    pub fn due(&self) -> Option<Instant> {
        if self.held.is_some() {
            return None;
        }
        self.shown.iter().filter_map(|shown| shown.until).min()
    }

    /// Takes away what has been shown for long enough.
    pub fn tick(&mut self, now: Instant) -> Vec<Effect> {
        if self.held.is_some() {
            return Vec::new();
        }
        let over = |shown: &mut Shown| shown.until.is_some_and(|until| until <= now);
        let gone: Vec<Shown> = self.shown.extract_if(.., over).collect();
        gone.into_iter()
            .flat_map(|shown| self.leaves(shown.notice))
            .collect()
    }

    /// The pointer came or went. While it is there, everything stays.
    pub fn hover(&mut self, on: bool, now: Instant) {
        match (self.held, on) {
            (None, true) => self.held = Some(now),
            (Some(since), false) => {
                self.held = None;
                let paused = now.saturating_duration_since(since);
                for until in self.shown.iter_mut().filter_map(|s| s.until.as_mut()) {
                    *until = (*until + paused).max(now + AFTER_HOVER);
                }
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
            .flat_map(|shown| self.leaves(shown.notice))
            .collect()
    }

    fn take_shown(&mut self, id: u32) -> Option<Notice> {
        let at = self.shown.iter().position(|s| s.notice.id == id)?;
        let notice = self.shown.remove(at).notice;
        if self.shown.is_empty() {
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
        }
    }

    /// The owner chose a button, or clicked on the notification itself: then `key` is empty.
    pub fn choose(&mut self, id: u32, key: &str) -> Vec<Effect> {
        let Some(shown) = self.shown.iter().find(|s| s.notice.id == id) else {
            return Vec::new();
        };
        let resident = shown.notice.resident;
        let effects = answer(&shown.notice, key);
        if !(resident && effects.iter().any(|e| matches!(e, Effect::Chosen { .. }))) {
            self.take_shown(id);
            return effects;
        }
        effects
            .into_iter()
            .filter(|effect| !matches!(effect, Effect::Closed { .. }))
            .collect()
    }

    /// The same from the list in the taskbar. A missed one leaves the list. `None` if it isn't there any more.
    pub fn answer(&mut self, id: u32, key: &str) -> Option<Vec<Effect>> {
        if self.shown().any(|notice| notice.id == id) {
            return Some(self.choose(id, key));
        }
        let notice = self.take_missed(id)?;
        let mut effects = answer(&notice, key);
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

    /// The owner has looked at the list.
    pub fn seen(&mut self) -> Vec<Effect> {
        let any = self.missed.iter().any(|kept| kept.new);
        self.missed.iter_mut().for_each(|kept| kept.new = false);
        if any {
            vec![Effect::Missed]
        } else {
            Vec::new()
        }
    }

    /// An app has left the bus. Its notifications stay, but nothing of it can answer any more.
    pub fn left(&mut self, sender: &str) -> Vec<Effect> {
        let shown = self.shown.iter_mut().map(|s| &mut s.notice);
        shown
            .filter(|notice| notice.sender == sender)
            .for_each(Notice::let_go);
        let mut effects = Vec::new();
        for kept in &mut self.missed {
            if kept.notice.sender == sender {
                kept.notice.let_go();
                effects = vec![Effect::Missed];
            }
        }
        effects
    }

    /// Everyone who may still get an answer.
    pub fn senders(&self) -> Vec<String> {
        let mut all: Vec<String> = self
            .shown()
            .chain(self.missed.iter().map(|m| &m.notice))
            .map(|notice| notice.sender.clone())
            .filter(|sender| !sender.is_empty())
            .collect();
        all.sort();
        all.dedup();
        all
    }

    /// All of them for the taskbar, the newest first. Those on the screen come before the missed ones.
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
            .map(|shown| one(&shown.notice, false, true))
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
                .chain(self.shown().map(|notice| one(notice, true, true)))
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
            let notice = Notice {
                picture: picture(saved.entry.as_deref()),
                id: saved.id,
                sender: saved.sender,
                app: saved.app,
                entry: saved.entry,
                title: saved.title,
                text: vec![Span {
                    text: saved.text,
                    ..Span::default()
                }],
                buttons: saved.buttons,
                default: saved.default,
                urgency: saved.urgency,
                transient: saved.transient,
                resident: saved.resident,
                timeout: saved.timeout,
                time: saved.time,
            };
            if saved.shown && notices.shown.len() < MOST_SHOWN {
                let until = notices.until(&notice, now);
                notices.shown.push(Shown { notice, until });
            } else if notices.missed.len() < MOST_MISSED {
                notices.missed.push(Kept {
                    notice,
                    new: saved.new,
                });
            }
        }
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
fn answer(notice: &Notice, key: &str) -> Vec<Effect> {
    let known = match key {
        "" | "default" => notice.default,
        key => notice.buttons.iter().any(|button| button.key == key),
    };
    let key = if key.is_empty() { "default" } else { key };
    let first = if known {
        Some(Effect::Chosen {
            sender: notice.sender.clone(),
            id: notice.id,
            key: key.to_owned(),
        })
    } else {
        // The app itself is the best answer for one that says nothing more.
        notice.entry.clone().map(Effect::Open)
    };
    first
        .into_iter()
        .chain(closed(notice, Reason::Dismissed))
        .collect()
}

/// Cuts everything to a size that fits, and leaves out what isn't text.
fn check(asked: Asked, id: u32, time: String) -> Notice {
    let mut app = plain(&asked.app, 60);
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

        fn titles(&self) -> Vec<&str> {
            self.notices.shown().map(|n| n.title.as_str()).collect()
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
    fn one_goes_by_itself_and_is_missed() {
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
        assert_eq!(desk.notices.answer(id, ""), None);
    }

    #[test]
    fn urgency_decides_how_long() {
        let mut desk = Desk::new();
        for (title, urgency) in [("low", 0), ("normal", 1), ("critical", 2), ("odd", 77)] {
            desk.notify(Asked {
                urgency: Urgency::from_byte(urgency),
                ..asked(title)
            });
        }
        desk.after(4);
        assert_eq!(desk.titles(), ["normal", "critical", "odd"]);
        desk.after(3);
        assert_eq!(desk.titles(), ["critical"]);
        desk.after(100_000);
        assert_eq!(desk.titles(), ["critical"], "it waits for the owner");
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
        assert_eq!(desk.titles(), ["For ever"]);
        assert!(
            !desk.notices.missed()[0].opens,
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
        assert_eq!(
            desk.titles(),
            ["Copying, 90%", "Other"],
            "it stays where it was"
        );
        desk.after(3);
        assert_eq!(desk.titles(), ["Copying, 90%"], "its time began again");
        desk.after(10);
        assert_eq!(desk.missed(), ["Copying, 90%", "Other"]);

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
        assert_eq!(desk.titles(), ["Copied"]);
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
    fn many_at_once_do_not_cover_the_desktop() {
        let mut desk = Desk::new();
        desk.notify(Asked {
            urgency: Urgency::Critical,
            ..asked("critical")
        });
        for number in 0..200 {
            desk.notify(asked(&format!("{number}")));
        }
        assert_eq!(desk.titles(), ["critical", "197", "198", "199"]);
        assert_eq!(desk.missed().len(), MOST_MISSED);
        assert_eq!(desk.missed()[0], "196", "the newest first");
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
        assert_eq!(desk.titles(), ["a", "b"]);
        desk.notices.hover(false, desk.now);
        assert_eq!(desk.notices.due(), Some(desk.now + Duration::from_secs(2)));
        desk.after(2);
        assert_eq!(desk.titles(), ["b"]);
    }

    #[test]
    fn one_that_was_closed_under_the_pointer_does_not_hold_the_next() {
        let mut desk = Desk::new();
        let id = desk.notify(asked("a"));
        desk.notices.hover(true, desk.now);
        assert_eq!(desk.notices.dismiss(id), [over(id, Reason::Dismissed)]);
        desk.notify(asked("b"));
        assert!(desk.notices.due().is_some());
    }

    #[test]
    fn a_click_a_button_and_the_close_box() {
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
            [
                Effect::Open("thunderbird".into()),
                over(id, Reason::Dismissed)
            ],
            "without anything better, the app itself"
        );
        let id = desk.notify(asked("d"));
        assert_eq!(desk.notices.dismiss(id), [over(id, Reason::Dismissed)]);
        assert!(desk.missed().is_empty());
    }

    #[test]
    fn a_resident_one_stays_when_a_button_is_used() {
        let mut desk = Desk::new();
        let id = desk.notify(Asked {
            resident: true,
            ..with_actions("Player")
        });
        assert_eq!(desk.notices.choose(id, "reply"), [chosen(id, "reply")]);
        assert_eq!(desk.titles(), ["Player"]);
        assert_eq!(desk.notices.dismiss(id), [over(id, Reason::Dismissed)]);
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
        assert!(desk.titles().is_empty());
        assert_eq!(desk.missed(), ["meanwhile", "before"]);
        assert!(desk.notices.lock(false).is_empty());
        desk.notify(asked("after"));
        assert_eq!(desk.titles(), ["after"]);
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
        assert!(desk.notices.shown().next().unwrap().buttons.is_empty());
        assert_eq!(desk.notices.choose(id, ""), [Effect::Open("chat".into())]);
    }

    #[test]
    fn the_list_is_read_and_emptied() {
        let mut desk = Desk::new();
        for title in ["a", "b", "c"] {
            desk.notify(asked(title));
        }
        desk.after(10);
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
        assert_eq!(again.shown().count(), 1);
        assert!(again.due().is_some());
        assert_eq!(again.notify(asked("next"), desk.now, TIME.into()).0, 3);
        assert_eq!(again.answer(1, "reply").unwrap()[0], chosen(1, "reply"));

        // From another version, or broken.
        let odd: Saved =
            serde_json::from_str(r#"{"notices":[{"id":7,"more":1},{}],"x":{}}"#).unwrap();
        assert_eq!(Notices::restore(odd, desk.now, any).missed().len(), 1);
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
        let notice = desk.notices.shown().next().unwrap();
        assert_eq!(notice.app, "App");
        assert!(notice.title.chars().count() <= 201);
        assert_eq!(notice.text.len(), 1);
        assert_eq!(notice.buttons.len(), MOST_BUTTONS);
        assert_eq!(notice.entry, None);
        assert_eq!(desk.notices.due(), Some(desk.now + LONGEST));
    }
}
