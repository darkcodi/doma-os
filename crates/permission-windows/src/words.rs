//! The words of the approved windows. Names of apps, files and addresses come from strangers, so nothing here lets a control
//! character or an endless line through.

use doma_permissions::{App, Everywhere, Kind, Level, May, Source};
use jiff::{Timestamp, ZonedDateTime};

/// If nobody can say what apps may do.
pub const GONE: &str = "What apps may do can't be read right now, so nothing here can be changed.";

/// In place of an answer, for an app that may do everything.
pub const NOT_ISOLATED: &str = "Not isolated";

/// So many letters of a name are more than any list has room for.
const MOST: usize = 200;

/// A line on the left of **App Permissions**.
pub fn kind(kind: Kind) -> &'static str {
    match kind {
        Kind::Internet => "Internet",
        Kind::Folders => "Folders and files",
        Kind::Programs => "Other programs",
        Kind::Home => "Devices at home",
        Kind::Screen => "Screen",
        Kind::Camera => "Camera",
        Kind::Microphone => "Microphone",
        Kind::Clipboard => "Clipboard",
    }
}

/// The icon beside it, by its name in the look.
pub fn kind_icon(kind: Kind) -> &'static str {
    match kind {
        Kind::Internet => "internet",
        Kind::Folders => "folder",
        Kind::Programs => "programs",
        Kind::Home => "computers",
        Kind::Screen => "display",
        Kind::Camera => "webcam",
        Kind::Microphone => "microphone",
        Kind::Clipboard => "note",
    }
}

/// The same in an address: `doma:settings/permissions/folders`.
pub fn kind_key(kind: Kind) -> &'static str {
    match kind {
        Kind::Internet => "internet",
        Kind::Folders => "folders",
        Kind::Programs => "programs",
        Kind::Home => "home",
        Kind::Screen => "screen",
        Kind::Camera => "camera",
        Kind::Microphone => "microphone",
        Kind::Clipboard => "clipboard",
    }
}

pub const LEVELS: [Level; 3] = [Level::No, Level::Ask, Level::Yes];

pub fn level(level: Level) -> &'static str {
    match level {
        Level::No => "No",
        Level::Ask => "Ask me",
        Level::Yes => "Yes",
    }
}

pub fn yes(allow: bool) -> &'static str {
    if allow { "Yes" } else { "No" }
}

/// What can be chosen for a folder, or for a file.
pub fn mays(is_folder: bool) -> &'static [May] {
    match is_folder {
        true => &[May::Read, May::ReadAndChange, May::EmptyFolder, May::No],
        false => &[May::Read, May::ReadAndChange, May::No],
    }
}

pub fn may(may: May) -> &'static str {
    match may {
        May::No => "No",
        May::EmptyFolder => "Empty folder",
        May::Read => "Read",
        May::ReadAndChange => "Read and change",
    }
}

pub fn source(source: Source) -> &'static str {
    match source {
        Source::Nixpkgs => "From nixpkgs",
        Source::Flathub => "From Flathub",
        Source::Download => "Downloaded",
    }
}

/// Text from a stranger on one line, without anything that isn't text or that turns the words around it, and not endlessly long.
pub fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut letters = 0;
    for c in text.chars() {
        if letters == MOST {
            out.push('…');
            break;
        }
        match c {
            '\u{ad}'
            | '\u{61c}'
            | '\u{115f}'
            | '\u{1160}'
            | '\u{3164}'
            | '\u{ffa0}'
            | '\u{e0000}'..='\u{e0fff}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}'
            | '\u{feff}' => {}
            c if c.is_control() || c == '\u{2028}' || c == '\u{2029}' => {
                out.push('\u{fffd}');
                letters += 1;
            }
            c => {
                out.push(c);
                letters += 1;
            }
        }
    }
    out
}

/// What people call an app. Its ID if nobody knows more.
pub fn app(app: &App) -> String {
    let name = plain(app.name.trim());
    match name.is_empty() {
        true => plain(&app.app),
        false => name,
    }
}

/// `Pictures / sea.png` for `~/Pictures/sea.png`. Outside of Home, the whole path.
pub fn place(path: &str) -> String {
    match path.strip_prefix('~') {
        Some("" | "/") => "Home".into(),
        Some(rest) if rest.starts_with('/') => plain(&rest[1..].replace('/', " / ")),
        _ => plain(path),
    }
}

/// The last name in a path, for a sentence.
pub fn name_of(path: &str) -> String {
    match path.trim_end_matches('/').rsplit('/').next() {
        Some("~" | "") | None => place(path),
        Some(name) => plain(name),
    }
}

/// The icon of a file or folder by its name alone. Nothing looks at the disk for it.
pub fn place_icon(path: &str, is_folder: bool) -> &'static str {
    if is_folder {
        return match path {
            "~" => "home",
            "~/Desktop" => "desktop",
            "~/Documents" => "documents",
            "~/Downloads" => "downloads",
            "~/Music" => "music",
            "~/Pictures" => "pictures",
            "~/Projects" => "projects",
            "~/Videos" => "videos",
            _ => "folder",
        };
    }
    let name = path.rsplit('/').next().unwrap_or_default();
    let ending = name.rsplit_once('.').map(|(_, ending)| ending);
    match ending.unwrap_or_default().to_lowercase().as_str() {
        "avif" | "bmp" | "gif" | "heic" | "jpeg" | "jpg" | "jxl" | "png" | "svg" | "tif"
        | "tiff" | "webp" => "image",
        "aac" | "flac" | "m4a" | "mp3" | "oga" | "ogg" | "opus" | "wav" => "audio",
        "avi" | "m4v" | "mkv" | "mov" | "mp4" | "webm" => "video",
        "conf" | "csv" | "json" | "log" | "md" | "toml" | "txt" | "yaml" | "yml" => "text",
        "7z" | "gz" | "rar" | "tar" | "xz" | "zip" | "zst" => "archive",
        "doc" | "docx" | "odt" | "rtf" => "document",
        "ods" | "xls" | "xlsx" => "sheet",
        "odp" | "ppt" | "pptx" => "slides",
        "blend" | "obj" | "stl" => "model",
        "pdf" => "pdf",
        _ => "file",
    }
}

/// For the columns **Last used** and **Last started**: `Today 13:58`, `Yesterday`, `Monday`, `12 December`, `12 December 2025` and
/// `Never`.
pub fn last(at: Option<i64>, now: &ZonedDateTime) -> String {
    let Some(at) = at.and_then(|at| Timestamp::from_second(at).ok()) else {
        return "Never".into();
    };
    let at = at.to_zoned_datetime(now.time_zone().clone());
    let since = at.date().until(now.date());
    // A clock that is a little off never makes something happen tomorrow.
    match since.map_or(0, |span| span.get_days()).max(0) {
        0 => at.strftime("Today %H:%M").to_string(),
        1 => "Yesterday".into(),
        2..=6 => at.strftime("%A").to_string(),
        _ if at.year() == now.year() => at.strftime("%-d %B").to_string(),
        _ => at.strftime("%-d %B %Y").to_string(),
    }
}

/// `1 address`, `3 addresses`
pub fn counted(count: usize, one: &str, many: &str) -> String {
    match count {
        1 => format!("1 {one}"),
        count => format!("{count} {many}"),
    }
}

/// The question after a change that the running app doesn't feel yet, and what is behind it.
pub fn restart(name: &str) -> (String, String) {
    (
        format!("{name} has to start again before all of this counts."),
        format!("What you haven't saved in there is lost if you restart {name} now."),
    )
}

/// Before an app gets a home folder of its own, or goes back to the owner's: it then looks as if it were new, and nothing is lost.
/// `None` if neither of it happens.
pub fn other_home(name: &str, was: &App, now: &App) -> Option<String> {
    Some(match (was.everything, now.everything) {
        (true, false) if now.decided => format!(
            "{name} then goes back to its own home folder and to your answers from before. What it has kept in yours stays there, \
             and comes back if you choose Allow everything."
        ),
        (true, false) => format!(
            "The next time it opens, Doma asks what it may do. {name} then starts with a home folder of its own, which is empty at \
             first. What it has kept so far stays in yours, and comes back if you choose Allow everything."
        ),
        // One that never ran has kept nothing.
        (false, true) if was.decided || was.last_opened.is_some() => format!(
            "{name} may then do everything, as if it weren't isolated, and uses your home folder. What it has kept in its own stays \
             there."
        ),
        _ => return None,
    })
}

/// The box that turns something off for all apps, and whether it is ticked.
pub fn switch(kind: Kind, everywhere: &Everywhere) -> Option<(&'static str, bool)> {
    match kind {
        Kind::Camera => Some(("No app may use the camera", everywhere.camera_off)),
        Kind::Microphone => Some(("No app may use the microphone", everywhere.microphone_off)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_read_like_the_rest_of_doma() {
        let now: ZonedDateTime = "2026-12-29T14:05:00+01:00[+01:00]".parse().unwrap();
        let last = |time: &str| last(Some(time.parse::<Timestamp>().unwrap().as_second()), &now);
        assert_eq!(last("2026-12-29T13:58:00+01:00"), "Today 13:58");
        assert_eq!(last("2026-12-29T18:00:00+01:00"), "Today 18:00");
        assert_eq!(last("2026-12-28T23:59:00+01:00"), "Yesterday");
        assert_eq!(last("2026-12-25T10:00:00+01:00"), "Friday");
        assert_eq!(last("2026-12-03T10:00:00+01:00"), "3 December");
        assert_eq!(last("2025-12-03T10:00:00+01:00"), "3 December 2025");
        assert_eq!(super::last(None, &now), "Never");
        assert_eq!(super::last(Some(i64::MAX), &now), "Never");
    }

    #[test]
    fn another_home_folder_is_said_before_it_counts() {
        let app = |everything, decided| App {
            everything,
            decided,
            ..App::default()
        };
        let said = |was, now| other_home("Firefox", &was, &now).unwrap_or_default();
        let alone = said(app(true, true), app(false, false));
        assert!(alone.contains("Doma asks what it may do. Firefox then starts with a home"));
        assert!(alone.contains("empty at first. What it has kept so far stays in yours"));
        let again = said(app(true, true), app(false, true));
        assert!(again.contains("its own home folder") && again.contains("your answers"));
        let free = said(app(false, true), app(true, true));
        assert!(free.contains("uses your home folder. What it has kept in its own stays there."));
        // Nothing of it changes, or there is nothing yet.
        for (was, now) in [(true, true), (false, false)] {
            assert_eq!(said(app(was, true), app(now, true)), "");
        }
        assert_eq!(said(app(false, false), app(true, true)), "");
    }

    #[test]
    fn names_from_strangers_stay_on_one_line() {
        assert_eq!(plain("a\nb\u{202e}c\0"), "a\u{fffd}bc\u{fffd}");
        assert_eq!(plain("a\u{61c}\u{3164}b\u{ad}"), "ab");
        assert_eq!(plain(&"x".repeat(5000)).chars().count(), MOST + 1);
        let nameless = App {
            app: "download.x.0123".into(),
            name: " ".into(),
            ..App::default()
        };
        assert_eq!(app(&nameless), "download.x.0123");
    }

    #[test]
    fn places_read_as_in_the_pictures() {
        assert_eq!(place("~/Pictures/sea.png"), "Pictures / sea.png");
        assert_eq!(place("~"), "Home");
        assert_eq!(place("/run/media/stick"), "/run/media/stick");
        assert_eq!(name_of("~/Pictures/sea.png"), "sea.png");
        assert_eq!(name_of("~"), "Home");
        assert_eq!(place_icon("~/Pictures/sea.PNG", false), "image");
        assert_eq!(place_icon("~/Work/Pictures", true), "folder");
    }
}
