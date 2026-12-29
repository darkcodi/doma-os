//! What stands in the window of a question, and which answer each button gives. Nothing here draws.

use crate::words::{self, app, cut, host, name, short_name};
use doma_permissions::{Answer, From, Question, Request, site};
use std::net::IpAddr;

/// A question, ready to be drawn. All words in it are safe to read.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Sheet {
    /// `GIMP`
    pub title: String,
    /// `GIMP wants to open sea.png in Pictures.`
    pub head: String,
    /// What it is about, word for word: an address, a path, a command.
    pub exactly: Option<Exactly>,
    pub more: Vec<String>,
    /// How far a yes goes. Empty if there is nothing to choose, or if a button says it.
    pub reach: Vec<Reach>,
    /// What can be ticked, and what is ticked at first.
    pub boxes: Vec<(Tick, String, bool)>,
    /// From left to right. The default one is used by `Return`.
    pub buttons: Vec<Button>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Exactly {
    /// A line, with its middle cut out if there is no room.
    Line(String),
    /// All of it can be read, whatever its length.
    Whole(String),
}

/// `All of blender.org`, and the rule for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reach {
    pub words: String,
    /// As in [`Answer::wider`].
    pub wider: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tick {
    /// **It may also change it**
    Change,
    /// **Only until GIMP is closed**
    UntilClosed,
    /// **Don't ask again for Telegram and Firefox**
    Again,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Button {
    /// `allow`: a part of its ID.
    pub id: &'static str,
    pub words: String,
    pub yes: bool,
    pub wider: Option<String>,
    pub is_default: bool,
}

/// What is chosen in the window right now.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Picks {
    pub ticked: Vec<Tick>,
    /// Which of [`Sheet::reach`].
    pub reach: usize,
}

const DONT_ALLOW: &str = "Don't allow";

fn yes(id: &'static str, words: impl Into<String>, wider: Option<String>) -> Button {
    Button {
        id,
        words: words.into(),
        yes: true,
        wider,
        is_default: true,
    }
}

fn no(words: &str) -> Button {
    Button {
        id: "deny",
        words: words.into(),
        yes: false,
        wider: None,
        is_default: false,
    }
}

fn reach(words: impl Into<String>, wider: Option<&str>) -> Reach {
    Reach {
        words: words.into(),
        wider: wider.map(str::to_owned),
    }
}

impl Sheet {
    /// `home` is the owner's folder, in case a path is written out.
    pub fn new(question: &Question, home: Option<&str>) -> Sheet {
        let app = app(&question.name);
        let until_closed = (
            Tick::UntilClosed,
            format!("Only until {app} is closed"),
            false,
        );
        let allow = || vec![yes("allow", "Allow", None), no(DONT_ALLOW)];
        let base = Sheet {
            title: app.clone(),
            boxes: vec![until_closed],
            ..Sheet::default()
        };
        match &question.request {
            Request::File {
                path,
                is_folder,
                change,
            } => file(base, &short_path(path, home), *is_folder, *change),
            Request::Internet { name, ip, .. } => internet(base, name.as_deref(), *ip),
            Request::Home { name, ip, .. } => at_home(base, name.as_deref(), *ip),
            Request::Program {
                program,
                from,
                command,
            } => start(base, program, *from, command),
            Request::Open {
                with, name, target, ..
            } => open(base, if name.is_empty() { with } else { name }, target),
            Request::Screen => Sheet {
                head: format!("{app} wants to see your screen."),
                more: vec!["It can take pictures of it and record it.".into()],
                buttons: allow(),
                ..base
            },
            Request::Camera => Sheet {
                head: format!("{app} wants to use the camera."),
                buttons: allow(),
                ..base
            },
            Request::Microphone => Sheet {
                head: format!("{app} wants to use the microphone."),
                buttons: allow(),
                ..base
            },
            Request::Clipboard => Sheet {
                head: format!("{app} wants to read the clipboard."),
                more: vec!["What you copy in other apps is in there.".into()],
                buttons: allow(),
                ..base
            },
        }
    }

    /// What is ticked when the window opens.
    pub fn picks(&self) -> Picks {
        Picks {
            ticked: self
                .boxes
                .iter()
                .filter(|(_, _, on)| *on)
                .map(|(tick, ..)| *tick)
                .collect(),
            reach: 0,
        }
    }

    /// The answer that a button gives. `None` if there is no such button.
    pub fn answer(&self, id: &str, picks: &Picks) -> Option<Answer> {
        let button = self.buttons.iter().find(|button| button.id == id)?;
        let has = |tick: Tick| picks.ticked.contains(&tick);
        let chosen = self
            .reach
            .get(picks.reach)
            .and_then(|reach| reach.wider.clone());
        let can_ask_again = self.boxes.iter().any(|(tick, ..)| *tick == Tick::Again);
        Some(Answer {
            allow: button.yes,
            wider: button
                .yes
                .then(|| button.wider.clone().or(chosen))
                .flatten(),
            change: button.yes && has(Tick::Change),
            until_closed: has(Tick::UntilClosed),
            once: can_ask_again && !has(Tick::Again),
        })
    }
}

/// Nobody has answered: the window was closed, or it was open for too long. A no for this one time.
pub fn unanswered() -> Answer {
    Answer {
        once: true,
        ..Answer::default()
    }
}

// --- Files --------------------------------------------------------------------------------------------------------------

/// `~/Pictures/sea.png` for `/home/ana/Pictures/sea.png`, without `//`, `.` and a slash at the end.
fn short_path(path: &str, home: Option<&str>) -> String {
    let home = home
        .map(|home| home.trim_end_matches('/'))
        .filter(|home| !home.is_empty());
    let rest = home
        .and_then(|home| path.strip_prefix(home))
        .filter(|rest| rest.is_empty() || rest.starts_with('/'));
    let path = match rest {
        Some(rest) => format!("~{rest}"),
        None => path.to_owned(),
    };
    let parts = path.split('/').filter(|part| !matches!(*part, "" | "."));
    let parts: Vec<&str> = parts.collect();
    let root = if path.starts_with('/') { "/" } else { "" };
    format!("{root}{}", parts.join("/"))
}

/// All of Home, all of a computer, or a folder that is only there to hold those of others. Nobody gives that away in passing.
fn is_too_wide(folder: &str) -> bool {
    if folder.split('/').any(|part| matches!(part, "." | "..")) {
        return true;
    }
    if folder.starts_with("~/") {
        return false;
    }
    let parts: Vec<&str> = folder.split('/').filter(|part| !part.is_empty()).collect();
    match parts[..] {
        [] | [_] | ["home", _] | ["run", "media", _] | ["run", "media" | "user"] => true,
        ["media", _] | ["run", "user", _] => true,
        _ => !folder.starts_with('/'),
    }
}

/// What people call a folder.
fn folder_name(folder: &str) -> &str {
    match folder {
        "~" => "Home",
        "/" => "the computer",
        folder => folder.rsplit('/').next().unwrap_or(folder),
    }
}

fn file(base: Sheet, path: &str, is_folder: bool, change: bool) -> Sheet {
    let app = &base.title;
    let (parent, own) = match path.rsplit_once('/') {
        Some(("", own)) => ("/", own),
        Some((parent, own)) => (parent, own),
        None => (path, path),
    };
    let folder = if is_folder { path } else { parent };
    let known = |folder: &str| match folder {
        "~" | "/" => folder_name(folder).to_owned(),
        folder => name(folder_name(folder)),
    };
    let head = match (is_folder, change) {
        (false, false) => format!("{app} wants to open {} in {}.", name(own), known(folder)),
        (false, true) => format!("{app} wants to change {} in {}.", name(own), known(folder)),
        (true, false) => format!("{app} wants to look into {}.", known(folder)),
        (true, true) => format!("{app} wants to change files in {}.", known(folder)),
    };
    let too_wide = is_too_wide(folder);
    // The name alone says which folder it is only for those right in Home.
    let is_clear = match folder.strip_prefix("~/") {
        Some(rest) => !rest.contains('/'),
        None => folder == "~",
    };
    let exactly = (!is_clear).then(|| Exactly::Line(words::path(path)));

    if is_folder && too_wide {
        return Sheet {
            head,
            exactly,
            more: vec![format!(
                "Everything of yours is in there. To allow it, open {app}'s properties."
            )],
            boxes: Vec::new(),
            buttons: vec![Button {
                is_default: true,
                ..no(DONT_ALLOW)
            }],
            ..base
        };
    }
    let mut buttons = Vec::new();
    if !is_folder {
        buttons.push(yes("this", "Only this file", None));
    }
    if !too_wide {
        buttons.push(Button {
            is_default: is_folder,
            ..yes(
                "folder",
                format!("All of {}", short_name(folder_name(folder))),
                // The folder itself is what the app asked for.
                (!is_folder).then(|| folder.to_owned()),
            )
        });
    }
    buttons.push(no(DONT_ALLOW));
    let mut boxes = vec![(Tick::Change, "It may also change it".into(), change)];
    boxes.extend(base.boxes);
    Sheet {
        head,
        exactly,
        boxes,
        buttons,
        title: base.title,
        ..Sheet::default()
    }
}

// --- Addresses ----------------------------------------------------------------------------------------------------------

fn internet(base: Sheet, name: Option<&str>, ip: Option<IpAddr>) -> Sheet {
    let name = name.filter(|name| !name.is_empty());
    let (what, more) = match (name, ip) {
        (Some(name), _) => (host(name), None),
        (None, Some(ip)) => (
            ip.to_string(),
            Some("It uses a number instead of a name, so Doma can't say whose address that is."),
        ),
        (None, None) => ("an address without a name".into(), None),
    };
    let mut reaches = vec![reach("Only this address", None)];
    // The rule for it counts for the site itself, too.
    if let Some(site) = name.and_then(site) {
        let wider = format!("*.{site}");
        reaches.push(reach(format!("All of {}", host(&site)), Some(&wider)));
    }
    reaches.push(reach("All of the internet", Some("*")));
    Sheet {
        head: format!("{} wants to use the internet.", base.title),
        more: std::iter::once(format!("It is trying to reach {what}."))
            .chain(more.map(str::to_owned))
            .collect(),
        reach: reaches,
        buttons: vec![yes("allow", "Allow", None), no(DONT_ALLOW)],
        ..base
    }
}

fn at_home(base: Sheet, name: Option<&str>, ip: Option<IpAddr>) -> Sheet {
    let name = name.filter(|name| !name.is_empty()).map(host);
    let what = match (name, ip) {
        (Some(name), Some(ip)) => format!("{name} ({ip})"),
        (Some(name), None) => name,
        (None, Some(ip)) => ip.to_string(),
        (None, None) => "one without a name".into(),
    };
    Sheet {
        head: format!("{} wants to use a device at home.", base.title),
        more: vec![format!("It is trying to reach {what}.")],
        reach: vec![
            reach("Only this device", None),
            reach("All devices at home", Some("*")),
        ],
        buttons: vec![yes("allow", "Allow", None), no(DONT_ALLOW)],
        ..base
    }
}

// --- Other programs -----------------------------------------------------------------------------------------------------

fn start(base: Sheet, program: &str, from: From, command: &str) -> Sheet {
    let app = &base.title;
    let program = name(program.rsplit('/').next().unwrap_or(program));
    let command = words::command(command);
    let more = match from {
        From::App => format!("It came with {app}, and can reach only what {app} can."),
        From::YourApps => {
            format!("It is one of your apps. Started by {app}, it can reach only what {app} can.")
        }
    };
    Sheet {
        head: format!("{app} wants to start {program}."),
        // Without a word more than its name, there is nothing to read.
        exactly: (!command.is_empty() && command != program).then_some(Exactly::Whole(command)),
        more: vec![more],
        boxes: vec![(
            Tick::Again,
            format!("Don't ask again for {app} and {program}"),
            false,
        )],
        buttons: vec![yes("allow", "Allow", None), no(DONT_ALLOW)],
        ..base
    }
}

/// `https://ana@doma.example/docs`: the kind of address, and the name of the site if it is a page.
fn page(target: &str) -> Option<(&str, String)> {
    let (scheme, rest) = target.split_once(':')?;
    let is_scheme = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c));
    if !is_scheme {
        return None;
    }
    let is_web = ["http", "https"]
        .iter()
        .any(|web| scheme.eq_ignore_ascii_case(web));
    if !is_web {
        return Some((scheme, String::new()));
    }
    // Browsers read both kinds of slash.
    let rest = rest.trim_start_matches(['/', '\\']);
    let authority = rest.split(['/', '\\', '?', '#']).next().unwrap_or(rest);
    let site = authority.rsplit('@').next().unwrap_or(authority);
    Some((scheme, host(site)))
}

fn open(base: Sheet, with: &str, target: &str) -> Sheet {
    let app = &base.title;
    let with = words::app(with);
    let again = (
        Tick::Again,
        format!("Don't ask again for {app} and {with}"),
        false,
    );
    let buttons = vec![
        Button {
            is_default: false,
            ..yes("allow", "Open", None)
        },
        Button {
            is_default: true,
            ..no("Don't open")
        },
    ];
    let shown = cut(&words::clean(target), 300, 60);
    let file = target.strip_prefix("file://").unwrap_or(target);
    let (what, exactly, more) = match page(target) {
        Some((_, site)) if !site.is_empty() => (
            "a page".to_owned(),
            Exactly::Whole(shown),
            // A name before an @ only looks like the site.
            format!("The address can carry words from {app} to {site}."),
        ),
        Some((scheme, _)) if !scheme.eq_ignore_ascii_case("file") => (
            if scheme.eq_ignore_ascii_case("mailto") {
                "a mail address".to_owned()
            } else {
                "a link".to_owned()
            },
            Exactly::Whole(shown),
            format!("The link can carry words from {app} to {with}."),
        ),
        _ => (
            name(
                file.trim_end_matches('/')
                    .rsplit('/')
                    .next()
                    .unwrap_or(file),
            ),
            Exactly::Line(words::path(file)),
            format!("{with} gets it from {app}."),
        ),
    };
    Sheet {
        head: format!("{app} wants to open {what} in {with}."),
        exactly: Some(exactly),
        more: vec![more],
        boxes: vec![again],
        buttons,
        ..base
    }
}

#[cfg(test)]
mod tests;
