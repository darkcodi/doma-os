//! The lines of the tab **Files and links**.

use super::Installed;
use doma_profile::files_called;
use std::collections::{BTreeMap, BTreeSet};

const LINK: &str = "x-scheme-handler/";
const HTTP: &str = "x-scheme-handler/http";
const HTTPS: &str = "x-scheme-handler/https";
const MAIL: &str = "x-scheme-handler/mailto";

/// A kind of files or links. Web addresses are two kinds and one line, as long as the same app has both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// At least one.
    pub kinds: Vec<String>,
    pub name: String,
    /// `.html, .htm`, or `http, https`.
    pub ending: String,
    /// The ID of the app that opens it.
    pub app: Option<String>,
}

impl Row {
    pub fn is_link(&self) -> bool {
        self.kinds[0].starts_with(LINK)
    }

    pub fn icon(&self) -> &'static str {
        match self.kinds[0].as_str() {
            MAIL | "message/rfc822" => "mail",
            "text/html" | "application/xhtml+xml" => "web",
            "inode/directory" => "folder",
            "text/calendar" => "calendar",
            kind if kind.starts_with(LINK) => "web",
            kind if kind.starts_with("font/") => "font",
            kind => doma_taskbar::installed::icon_for(kind),
        }
    }
}

/// What the profile takes as a kind. A desktop file can have anything in this place, and the name gets on screen.
fn is_kind(kind: &str) -> bool {
    let is_part = |part: &str| {
        let fits =
            |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "!#$&-^_.+".contains(c);
        part.starts_with(|c: char| c.is_ascii_alphanumeric()) && part.chars().all(fits)
    };
    let parts = kind.split_once('/');
    kind.len() <= 255 && parts.is_some_and(|(group, name)| is_part(group) && is_part(name))
}

/// Every kind that an installed app opens.
pub fn kinds(installed: &Installed) -> impl Iterator<Item = &str> {
    let all = installed.apps.iter().flat_map(|app| &app.kinds);
    let all: BTreeSet<&str> = all.map(String::as_str).collect();
    all.into_iter().filter(|kind| {
        // The second and the third stand for no kind of their own, and the last one for discs and players that are plugged in.
        let is_odd = installed.aliases.contains(*kind)
            || ["x-scheme-handler/unknown", "x-scheme-handler/about"].contains(kind)
            || kind.starts_with("x-content/");
        is_kind(kind) && !is_odd
    })
}

/// Links first, web addresses and e-mail before the others, and then the files: web pages, and the others by name.
pub fn all<'a>(
    installed: &Installed,
    chosen: &BTreeMap<String, String>,
    opens: impl Fn(&str) -> Option<&'a str>,
) -> Vec<Row> {
    let mut kinds: BTreeSet<&str> = kinds(installed).collect();
    kinds.extend(chosen.keys().map(String::as_str));
    let app = |kind: &str| opens(kind).map(str::to_owned);
    let is_one = [HTTP, HTTPS].iter().all(|kind| kinds.contains(kind)) && app(HTTP) == app(HTTPS);
    if is_one {
        kinds.remove(HTTP);
    }
    let row = |kind: &str| {
        let ending = match (kind.strip_prefix(LINK), installed.endings.get(kind)) {
            (Some(_), _) if kind == HTTPS && is_one => "http, https".into(),
            (Some(scheme), _) => scheme.to_owned(),
            (None, Some(endings)) => endings.join(", "),
            (None, None) => String::new(),
        };
        let second = (kind == HTTPS && is_one).then(|| HTTP.to_owned());
        Row {
            kinds: [kind.to_owned()].into_iter().chain(second).collect(),
            name: files_called(kind),
            ending,
            app: app(kind),
        }
    };
    let mut rows: Vec<Row> = kinds.into_iter().map(row).collect();
    rows.sort_by_cached_key(|row| {
        let place = match row.kinds[0].as_str() {
            HTTPS => 0,
            HTTP => 1,
            MAIL => 2,
            kind if kind.starts_with(LINK) => 3,
            "text/html" => 4,
            _ => 5,
        };
        (place, row.name.to_lowercase(), row.kinds[0].clone())
    });
    rows
}
