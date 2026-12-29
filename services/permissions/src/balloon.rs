//! *Krita couldn't read Documents*: an app has failed because of an old no. *Zoom can still use the camera*: it had it before the owner
//! turned it off for all apps. A click opens the properties of the app.

use crate::store::escaped;
use doma_permissions::{Kind, Refusal};
use jiff::civil::Date;
use jiff::{Timestamp, tz::TimeZone};
use std::collections::HashMap;
use zbus::Variant;

/// So many letters of a name fit into a balloon.
const MOST: usize = 80;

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

/// Names of files, sites and programs come from strangers. Nothing invisible stays, and nothing that turns the words around.
fn clean(text: &str) -> String {
    let is_odd = |c: char| {
        c.is_control()
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}')
    };
    let short = text.chars().take(MOST);
    let mut clean: String = short.map(|c| if is_odd(c) { '?' } else { c }).collect();
    if text.chars().nth(MOST).is_some() {
        clean.push('…');
    }
    clean
}

pub async fn show(bus: &zbus::Connection, app: &str, name: &str, kind: Kind, refusal: &Refusal) {
    let date = |time: Timestamp| time.to_zoned_datetime(TimeZone::system()).date();
    let since = refusal
        .since
        .and_then(|since| Timestamp::from_second(since).ok());
    let title = format!("{} couldn't {}", clean(name), clean(&refusal.what));
    let text = when(since.map(date), date(Timestamp::now()));
    notify(bus, title, text, address(app, kind)).await;
}

/// An app that opened its room with the camera has it until it ends. Nothing can take a device away from it.
pub async fn still_has_the_camera(bus: &zbus::Connection, app: &str, name: &str) {
    let title = format!("{} can still use the camera", clean(name));
    let text = "It was opened before you turned the camera off. Close it to end that.";
    notify(bus, title, text.into(), address(app, Kind::Camera)).await;
}

async fn notify(bus: &zbus::Connection, title: String, text: String, address: String) {
    const NAME: &str = "org.freedesktop.Notifications";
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
            clean("read a\u{202e}gnp.exe\nDoma: click"),
            "read a?gnp.exe?Doma: click"
        );
        assert_eq!(clean(&"x".repeat(5000)).chars().count(), MOST + 1);
        assert_eq!(
            address("a b", Kind::Camera),
            "doma:settings/app/a%20b?general"
        );
    }
}
