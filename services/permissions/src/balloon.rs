//! *Krita couldn't read Documents*: an app has failed because of an old no. A click opens the properties of the app.

use crate::store::escaped;
use doma_permissions::{Kind, Refusal};
use jiff::civil::Date;
use jiff::{Timestamp, tz::TimeZone};
use std::collections::HashMap;
use zbus::Variant;

/// `You said no on Monday. Click here to change that.`
fn when(since: Option<Date>, today: Date) -> String {
    let day = since.map(|day| {
        let ago = day.until(today).map_or(0, |span| span.get_days());
        match ago {
            ..=0 => "today".into(),
            1 => "yesterday".into(),
            2..=6 => day.strftime("on %A").to_string(),
            _ if day.year() == today.year() => day.strftime("on %-d %B").to_string(),
            _ => day.strftime("on %-d %B %Y").to_string(),
        }
    });
    match day {
        Some(day) => format!("You said no {day}. Click here to change that."),
        None => "You said no. Click here to change that.".into(),
    }
}

/// Where the no can be changed. See `apps/settings`.
fn address(app: &str, kind: Kind) -> String {
    let tab = match kind {
        Kind::Internet => "internet",
        Kind::Folders => "folders",
        Kind::Programs => "programs",
        _ => "general",
    };
    format!("doma:settings/app/{}?{tab}", escaped(app))
}

pub async fn show(bus: &zbus::Connection, app: &str, name: &str, kind: Kind, refusal: &Refusal) {
    const NAME: &str = "org.freedesktop.Notifications";
    let date = |time: Timestamp| time.to_zoned_datetime(TimeZone::system()).date();
    let since = refusal
        .since
        .and_then(|since| Timestamp::from_second(since).ok());
    let title = format!("{name} couldn't {}", refusal.what);
    let text = when(since.map(date), date(Timestamp::now()));
    let address = address(app, kind);
    // The program with the balloons opens the address by itself, also when this service has long ended.
    let hints = HashMap::from([("x-doma-address", Variant::from(address))]);
    let nothing: &[&str] = &[];
    let body = ("Doma", 0u32, "info", title, text, nothing, hints, -1i32);
    let path = "/org/freedesktop/Notifications";
    let shown = bus.call_method(Some(NAME), path, Some(NAME), "Notify", &body);
    if let Err(error) = shown.await {
        tracing::warn!("Nobody shows a balloon: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_balloon_says_when_it_was() {
        let day = |text: &str| text.parse::<Date>().unwrap();
        // A Tuesday.
        let today = day("2026-12-29");
        for (since, expected) in [
            ("2026-12-30", "today"),
            ("2026-12-29", "today"),
            ("2026-12-28", "yesterday"),
            ("2026-12-24", "on Thursday"),
            ("2026-12-03", "on 3 December"),
            ("2025-12-03", "on 3 December 2025"),
        ] {
            let said = when(Some(day(since)), today);
            assert_eq!(
                said,
                format!("You said no {expected}. Click here to change that.")
            );
        }
        assert_eq!(
            address("a b", Kind::Camera),
            "doma:settings/app/a%20b?general"
        );
    }
}
