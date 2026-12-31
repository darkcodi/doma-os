//! Puts the [`model`](crate::model) and the [`service`](crate::service) together, with real time. The window gets a
//! [`Picture`] of what to show, and sends back what the owner does.

use crate::model::{Effect, Notice, Notices, Saved};
use crate::service::{Apps, Call, Service, StartError};
use crate::starts;
use jiff::ZonedDateTime;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::Instant;
use zbus::Connection;

/// With nothing on the screen and nobody asking, the program ends after this time. The next notification starts it again.
pub const IDLE: Duration = Duration::from_secs(30);
/// Calls that were on their way when the name was given back arrive within this time.
const LATE: Duration = Duration::from_millis(200);

/// What the owner does with a notification on the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    Click(u32),
    Button(u32, String),
    Close(u32),
    /// The pointer came or went.
    Hover(bool),
    /// It shows its whole text now.
    Read(u32),
}

/// Everything the window needs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Picture {
    /// The one on the screen.
    pub shown: Option<Notice>,
    /// To keep for the next start.
    pub saved: Saved,
}

/// Shows notifications until nobody needs that any more. `tell` gets every new picture. An act comes with an activation token,
/// which may be empty.
pub async fn run(
    connection: Connection,
    apps: Arc<Apps>,
    saved: Saved,
    idle: Duration,
    clock: Option<ZonedDateTime>,
    mut acts: mpsc::UnboundedReceiver<(Act, String)>,
    tell: impl Fn(Picture),
) -> Result<(), StartError> {
    let (send, mut calls) = mpsc::unbounded_channel();
    let mut notices = Notices::restore(saved, now(), |entry| apps.picture(entry));
    let mut service = Service::start(connection, apps, send).await?;
    service.watch(notices.senders()).await;
    let mut last = Picture::default();
    let mut quiet_since = Instant::now();
    let mut count = 0;
    let mut shown_since = Instant::now();
    loop {
        notices.go_on(now());
        let mut shown = notices.shown().cloned();
        if shown.as_ref().map(|notice| notice.id) != last.shown.as_ref().map(|notice| notice.id) {
            shown_since = Instant::now();
        }
        let read_from = shown_since + starts::TOO_SOON;
        let mut is_fresh = false;
        if let Some(notice) = shown.as_mut().filter(|notice| notice.allows()) {
            is_fresh = Instant::now() < read_from;
            notice.is_fresh = is_fresh;
        }
        let picture = Picture {
            shown,
            saved: notices.save(),
        };
        if picture != last {
            let same = picture.shown == last.shown && notices.count() == count;
            count = notices.count();
            tell(picture.clone());
            last = picture;
            if !same {
                // The taskbar has those on its list as well.
                service.perform(vec![Effect::Missed], "").await;
            }
        }
        let due = notices.due().map(Instant::from_std);
        let ends = quiet_since + idle;
        tokio::select! {
            Some(call) = calls.recv() => {
                quiet_since = Instant::now();
                hear(call, clock.as_ref(), &mut notices, &mut service).await;
            }
            Some((act, token)) = acts.recv() => {
                quiet_since = Instant::now();
                let effects = match act {
                    Act::Click(id) => notices.choose(id, ""),
                    // Nobody has read it yet, so the click was for whatever was there before.
                    Act::Button(_, key)
                        if key == starts::ALLOW && is_fresh && Instant::now() < read_from =>
                    {
                        Vec::new()
                    }
                    Act::Button(id, key) => notices.choose(id, &key),
                    Act::Close(id) => notices.dismiss(id),
                    Act::Hover(on) => {
                        notices.hover(on, now());
                        Vec::new()
                    }
                    Act::Read(id) => {
                        notices.hold(id);
                        Vec::new()
                    }
                };
                service.perform(effects, &token).await;
                service.watch(notices.senders()).await;
            }
            () = tokio::time::sleep_until(due.unwrap_or(ends)), if due.is_some() => {
                quiet_since = Instant::now();
                let effects = notices.tick(now());
                service.perform(effects, "").await;
                service.watch(notices.senders()).await;
            }
            () = tokio::time::sleep_until(read_from), if is_fresh => {}
            () = tokio::time::sleep_until(ends), if notices.is_quiet() => {
                service.release().await;
                match tokio::time::timeout(LATE, calls.recv()).await {
                    Ok(Some(call)) => {
                        service.claim().await?;
                        quiet_since = Instant::now();
                        hear(call, clock.as_ref(), &mut notices, &mut service).await;
                    }
                    _ => return Ok(()),
                }
            }
            else => return Ok(()),
        }
    }
}

fn now() -> std::time::Instant {
    Instant::now().into_std()
}

async fn hear(
    call: Call,
    clock: Option<&ZonedDateTime>,
    notices: &mut Notices,
    service: &mut Service,
) {
    let effects = match call {
        Call::Notify(asked, answer) => {
            let time = clock
                .cloned()
                .unwrap_or_else(doma_toolkit::local_time)
                .strftime("%Y-%m-%dT%H:%M:%S%:z")
                .to_string();
            let (id, effects) = notices.notify(*asked, now(), time);
            // The app has to know the number before it hears anything about it.
            let _ = answer.send(id);
            effects
        }
        Call::Close(id) => notices.close(id),
        Call::Missed(answer) => {
            let list = serde_json::to_string(&notices.missed()).unwrap_or_else(|_| "[]".into());
            let _ = answer.send(list);
            Vec::new()
        }
        Call::Seen => notices.seen(),
        Call::MarkRead(ids) => notices.mark_read(&ids),
        Call::Answer(id, key, answer) => {
            let effects = notices.answer(id, &key);
            let _ = answer.send(effects.is_some());
            effects.unwrap_or_default()
        }
        Call::Forget(ids) => notices.forget(&ids),
        Call::Left(sender) => notices.left(&sender),
        Call::Locked(locked) => notices.lock(locked),
    };
    service.perform(effects, "").await;
    service.watch(notices.senders()).await;
}
