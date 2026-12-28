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

/// The changes that CUPS tells about. It isn't held awake by this.
///
/// Every program may send such a signal, so it only means that it is worth a look. What it says is never read.
pub struct Changes {
    signals: MessageStream,
    calm: Duration,
}

impl Changes {
    /// Begins to listen, and asks CUPS to say something. What was before that is for a look.
    pub async fn of(cups: &Cups) -> Result<Changes, Trouble> {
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
        let signals = MessageStream::for_match_rule(rule, &bus, NonZero::new(64))
            .await
            .map_err(odd)?;
        cups.subscribe().await?;
        Ok(Changes {
            signals,
            calm: TOGETHER,
        })
    }

    /// Waits for the next one. `false` once the bus is gone.
    ///
    /// `was_new` says whether the last look had anything new in it. While CUPS tries in vain to reach a printer, it says so every
    /// few seconds, and then the looks get rare.
    pub async fn next(&mut self, was_new: bool) -> bool {
        self.calm = match was_new {
            true => TOGETHER,
            false => (self.calm * 2).min(CALMEST),
        };
        loop {
            let Some(signal) = self.signals.next().await else {
                return false;
            };
            if signal.is_ok_and(|signal| counts(&signal)) {
                break;
            }
        }
        let end = tokio::time::Instant::now() + self.calm;
        while let Ok(Some(_)) = tokio::time::timeout_at(end, self.signals.next()).await {}
        true
    }
}

fn counts(signal: &zbus::Message) -> bool {
    let header = signal.header();
    header
        .member()
        .is_some_and(|name| CHANGES.contains(&name.as_str()))
}
