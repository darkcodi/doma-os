//! Waits for what the print service says on the system bus.

use crate::{Cups, Trouble};
use futures_util::StreamExt;
use std::num::NonZero;
use std::time::Duration;
use zbus::{Connection, MatchRule, MessageStream};

/// A document is several signals, one right after the other. They are one change.
const TOGETHER: Duration = Duration::from_millis(300);
/// How rare looks get while signals come and nothing is new.
const CALMEST: Duration = Duration::from_secs(20);

/// What a change is. CUPS also says that it starts and ends, and that isn't one: whoever asked it something then would start it
/// again, without an end.
const CHANGES: [&str; 11] = [
    "JobCreated",
    "JobState",
    "JobStopped",
    "JobCompleted",
    "JobConfigChanged",
    "JobProgress",
    "PrinterAdded",
    "PrinterDeleted",
    "PrinterModified",
    "PrinterStateChanged",
    "PrinterStopped",
];

/// Calls `changed` whenever something may be different, until the bus is gone. CUPS isn't held awake by this. `changed` returns
/// whether there really was something new: while CUPS tries in vain to reach a printer, it says so every few seconds, and then
/// the looks get rare.
///
/// Every program may send such a signal, so it only means that it is worth a look. What it says is never read.
pub async fn follow(cups: &Cups, mut changed: impl AsyncFnMut() -> bool) -> Result<(), Trouble> {
    let odd = |error: zbus::Error| {
        tracing::warn!("nobody says when something is printed: {error}");
        Trouble::Gone
    };
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.cups.cupsd.Notifier")
        .path("/org/cups/cupsd/Notifier")
        .build()
        .map_err(odd)?;
    let bus = Connection::system().await.map_err(odd)?;
    let mut signals = MessageStream::for_match_rule(rule, &bus, NonZero::new(64))
        .await
        .map_err(odd)?;
    cups.subscribe().await?;
    // Something may have happened before that.
    changed().await;
    let mut calm = TOGETHER;
    while let Some(signal) = signals.next().await {
        let counts = |signal: zbus::Result<zbus::Message>| {
            signal.is_ok_and(|signal| {
                let header = signal.header();
                let name = header.member();
                name.is_some_and(|name| CHANGES.contains(&name.as_str()))
            })
        };
        if !counts(signal) {
            continue;
        }
        let end = tokio::time::Instant::now() + calm;
        while let Ok(Some(_)) = tokio::time::timeout_at(end, signals.next()).await {}
        calm = match changed().await {
            true => TOGETHER,
            false => (calm * 2).min(CALMEST),
        };
    }
    Err(Trouble::Gone)
}
