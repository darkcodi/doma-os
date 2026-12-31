//! The running version and the time the computer started.

use super::*;
use doma_profile::{At, OFFICIAL_REPOSITORY, Origin, repository_name};
use jiff::{Timestamp, ZonedDateTime};
/// `Fork, next branch`, and where that is: `mira/doma`.
fn origin_words(origin: &Origin) -> (String, String) {
    let (address, at) = match origin {
        Origin::Release(_) => {
            let own = repository_name(OFFICIAL_REPOSITORY);
            return ("Official releases".into(), own.into());
        }
        Origin::Folder(folder) => {
            // The service may only say that there is one.
            let place = match folder.starts_with(['/', '~']) {
                true => plain(folder),
                false => String::new(),
            };
            return ("Folder".into(), place);
        }
        Origin::Repository { address, at } => (address, at),
    };
    let whose = if origin.is_official() {
        "Official"
    } else {
        "Fork"
    };
    let words = match at {
        // The lock file says which code this is, and nobody has compared it with the release.
        At::Release(name) if origin.is_official() => {
            format!("Doma {}, not an official release", short(name))
        }
        At::Release(_) => format!("{whose} releases"),
        At::Default => format!("{whose}, main branch"),
        At::Branch(name) => format!("{whose}, {} branch", short(name)),
        At::Commit(commit) => format!("{whose}, commit {}", words::short_revision(commit)),
    };
    (words, words::address(repository_name(address)))
}

/// `Today`, `Yesterday` or `12 December`, and the time.
fn day(time: &str, now: &ZonedDateTime) -> Option<(String, String)> {
    let then: Timestamp = time.parse().ok()?;
    let then = then.to_zoned_datetime(now.time_zone().clone());
    let day = match now.date().since(then.date()).ok()?.get_days() {
        // A clock that was wrong for a while says "tomorrow".
        ..=0 => "Today".into(),
        1 => "Yesterday".into(),
        _ => date(&then, now),
    };
    Some((day, then.strftime("%H:%M").to_string()))
}

fn date(then: &ZonedDateTime, now: &ZonedDateTime) -> String {
    let form = if then.year() == now.year() {
        "%-d %B"
    } else {
        "%-d %B %Y"
    };
    then.strftime(form).to_string()
}

/// `today 09:12`, or `21 December`: since when the computer has been running. It stays true while the window is open, and
/// nothing has to count.
pub fn since(then: &ZonedDateTime, now: &ZonedDateTime) -> String {
    match day(&then.timestamp().to_string(), now) {
        Some((day, clock)) if day == "Today" || day == "Yesterday" => {
            format!("{} {clock}", day.to_lowercase())
        }
        Some((day, _)) => day,
        None => String::new(),
    }
}

impl About {
    /// The running Doma build: what kind of source it has, and where that is.
    pub fn build(&self) -> (String, String) {
        match self.sources.ready() {
            // The name alone proves nothing: a fork can call itself 1.0.
            Some(s) if !s.official_build && is_official_build(&s.build) => (
                format!("Doma {}, not an official release", s.build),
                String::new(),
            ),
            Some(s) => origin_words(&Origin::of(&s.build)),
            None => (String::new(), String::new()),
        }
    }

    /// `1.0`, or where another build comes from. The name of a release alone proves nothing.
    pub fn version(&self) -> String {
        match self.sources.ready() {
            Some(sources) if sources.official_build => sources.build.clone(),
            _ => self.build().0,
        }
    }

    /// `4f1c9e2, 20 December 2026`: the commit that runs, as far as anybody knows it.
    pub fn commit(&self, now: &ZonedDateTime) -> String {
        let Some(sources) = self.sources.ready() else {
            return String::new();
        };
        let revision = sources.build_revision.as_deref().map(words::short_revision);
        let time = sources
            .build_time
            .as_deref()
            .and_then(|time| time.parse::<Timestamp>().ok());
        let day = time.map(|time| {
            let day = time.to_zoned_datetime(now.time_zone().clone());
            day.strftime("%-d %B %Y").to_string()
        });
        let parts: Vec<String> = revision.map(plain).into_iter().chain(day).collect();
        parts.join(", ")
    }
}
