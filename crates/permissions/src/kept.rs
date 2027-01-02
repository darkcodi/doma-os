//! The lasting answers as single lines, as the profile has them: `address *.blender.org` is `yes`.
//!
//! Only what the owner has answered for good is one. When something was used, what counts until an app is closed, how often an app has
//! asked, and files that were chosen in a dialog stay on this computer. So using an app changes no line.

use crate::address::Pattern;
use crate::changes::checked_program;
use crate::path;
use crate::questions::{Request, Verdict};
use crate::types::{Address, App, Change, Everywhere, FileRule, From, Kind, Level, May, Program};
use std::collections::{BTreeMap, BTreeSet};

/// Each answer by its name: what it is about, and after a space the address, path or program, if there is one.
pub type Lines = BTreeMap<String, String>;

const ANSWERED: &str = "answered";

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Internet => "internet",
        Kind::Home => "home",
        Kind::Folders => "folders",
        Kind::Programs => "programs",
        Kind::Screen => "screen",
        Kind::Camera => "camera",
        Kind::Microphone => "microphone",
        Kind::Clipboard => "clipboard",
    }
}

fn level_name(level: Level) -> &'static str {
    match level {
        Level::No => "no",
        Level::Ask => "ask",
        Level::Yes => "yes",
    }
}

fn level(value: &str) -> Option<Level> {
    let all = [Level::No, Level::Ask, Level::Yes];
    all.into_iter().find(|level| level_name(*level) == value)
}

fn may_name(may: May) -> &'static str {
    match may {
        May::No => "no",
        May::EmptyFolder => "empty-folder",
        May::Read => "read",
        May::ReadAndChange => "read-and-change",
    }
}

fn may(value: &str) -> Option<May> {
    let all = [May::No, May::EmptyFolder, May::Read, May::ReadAndChange];
    all.into_iter().find(|may| may_name(*may) == value)
}

/// Whether this Doma knows what a line with this name is about. One that a newer Doma has written isn't.
pub fn is_known(line: &str) -> bool {
    let (what, thing) = parts(line);
    let alone = ["everything", "first-start", "own-programs"].contains(&what)
        || Kind::ALL.iter().any(|kind| kind_name(*kind) == what);
    let named = [
        "address",
        "device",
        "file",
        "folder",
        "change-file",
        "change-folder",
        "program",
        "own-program",
        "open-with",
    ];
    if thing.is_empty() {
        alone
    } else {
        named.contains(&what)
    }
}

fn parts(line: &str) -> (&str, &str) {
    line.split_once(' ').unwrap_or((line, ""))
}

/// Something with lasting answers: one app, or what counts for all of them.
pub trait Kept: Clone {
    fn kept(&self) -> Lines;

    /// The same with these lasting answers and no others. Everything else stays. The error is a sentence.
    fn with_lines(&self, lines: &Lines) -> Result<Self, String>;

    /// Whether anything gets through here that `old` would have refused or asked about, or asks for what `old` refused.
    fn allows_more_than(&self, old: &Self) -> bool;

    /// Takes over what has changed elsewhere from `was` to `then`. Where this one hasn't changed since, `agreed` is enough: the owner
    /// has seen it. In every other case only what allows no more than now is taken, so nothing refused here comes back.
    fn take(&self, was: &Lines, then: &Lines, agreed: bool) -> Self {
        let mut now = self.clone();
        let names: BTreeSet<&String> = was.keys().chain(then.keys()).collect();
        let news = |name: &&&String| was.get(**name) != then.get(**name);
        let names: Vec<&String> = names.iter().filter(news).copied().collect();
        let with = |mut lines: Lines, names: &[&String]| {
            for name in names {
                match then.get(*name) {
                    Some(value) => _ = lines.insert(name.to_string(), value.clone()),
                    None => _ = lines.remove(*name),
                }
            }
            lines
        };
        // All of them together, if nobody has to look at each one.
        let ours = self.kept();
        if agreed
            && names.iter().all(|name| ours.get(*name) == was.get(*name))
            && let Ok(all) = self.with_lines(&with(ours, &names))
        {
            return all;
        }
        // Twice, because a file can only take the place of a folder with the same name once that is gone.
        for name in names.iter().chain(&names) {
            let lines = now.kept();
            let (ours, before, after) = (lines.get(*name), was.get(*name), then.get(*name));
            let is_unchanged = ours == before;
            if ours != after
                && let Ok(tried) = now.with_lines(&with(lines, &[name]))
                && (agreed && is_unchanged || !tried.allows_more_than(&now))
            {
                now = tried;
            }
        }
        now
    }
}

impl Kept for App {
    fn kept(&self) -> Lines {
        let mut lines = Lines::new();
        // Nobody has answered that.
        if self.everything && self.from_before == Some(true) {
            return lines;
        }
        let mut put = |what: &str, thing: &str, value: &str| {
            let name = if thing.is_empty() {
                what.to_owned()
            } else {
                format!("{what} {thing}")
            };
            lines.insert(name, value.to_owned());
        };
        if self.everything {
            put("everything", "", "yes");
        }
        if self.decided {
            put("first-start", "", ANSWERED);
        }
        for (kind, level) in &self.levels {
            put(kind_name(*kind), "", level_name(*level));
        }
        if let Some(level) = self.own_programs {
            put("own-programs", "", level_name(level));
        }
        for (what, list) in [("address", &self.addresses), ("device", &self.at_home)] {
            for line in list.iter().filter(|line| !line.until_closed) {
                put(what, &line.address, if line.allow { "yes" } else { "no" });
            }
        }
        // An app chooses the names that it asks about. One that nobody could read again would take the other lines along, so it stays here.
        let stays = |line: &FileRule| {
            !line.until_closed && path::checked(&line.path).as_ref() == Ok(&line.path)
        };
        for line in self.files.iter().filter(|line| stays(line)) {
            let answer = match self.from_dialogs.get(&line.path) {
                Some(before) => *before,
                None => Some(line.may),
            };
            if let Some(answer) = answer {
                let what = if line.is_folder { "folder" } else { "file" };
                put(what, &line.path, may_name(answer));
            }
        }
        for line in self.only_read.iter().filter(|line| stays(line)) {
            let what = if line.is_folder {
                "change-folder"
            } else {
                "change-file"
            };
            put(what, &line.path, "no");
        }
        let can_be_read =
            |line: &&Program| checked_program(&line.program).as_ref() == Ok(&line.program);
        for line in self
            .open_with
            .iter()
            .filter(can_be_read)
            .filter(|line| !line.until_closed)
        {
            if let Some(answer) = line.answer {
                put("open-with", &line.program, level_name(answer));
            }
        }
        for line in self
            .programs
            .iter()
            .filter(can_be_read)
            .filter(|line| !line.until_closed)
        {
            if let Some(answer) = line.answer {
                let what = match line.from {
                    From::App => "own-program",
                    From::YourApps => "program",
                };
                put(what, &line.program, level_name(answer));
            }
        }
        lines
    }

    fn with_lines(&self, lines: &Lines) -> Result<App, String> {
        let old = self.kept();
        if old == *lines {
            return Ok(self.clone());
        }
        // The old flag selected a different home on the computer where it was set. Another computer can take the
        // answers only. Keep every explicit restriction, including a No or Ask for a whole kind. Doing this here
        // lets take() check the resulting grants against local answers even for an interrupted arrival.
        if !old.contains_key("everything") && lines.get("everything").is_some_and(|v| v == "yes") {
            let mut listed = lines.clone();
            listed.remove("everything");
            for kind in Kind::ALL {
                listed
                    .entry(kind_name(kind).into())
                    .or_insert_with(|| "yes".into());
            }
            listed
                .entry("first-start".into())
                .or_insert_with(|| ANSWERED.into());
            return self.with_lines(&listed);
        }
        let mut new = self.clone();
        if self.from_before == Some(true) {
            (new.everything, new.decided, new.from_before) = (false, false, None);
        }
        for name in old.keys().filter(|name| old.get(*name) != lines.get(*name)) {
            new.drop_line(name);
        }
        let changed = lines
            .iter()
            .filter(|(name, value)| old.get(*name) != Some(value));
        for (name, value) in changed {
            let bad = || format!("\"{name}\" can't be \"{value}\".");
            new.add_line(name, value).ok_or_else(bad)??;
        }
        // A right to change a folder takes these away, and here both were said.
        for name in lines.keys() {
            let (what, thing) = parts(name);
            if what.starts_with("change-") {
                let path = path::checked(thing)?;
                let is_there = |line: &FileRule| line.path == path && !line.until_closed;
                if !new.only_read.iter().any(is_there) {
                    new.only_read.push(FileRule {
                        path,
                        may: May::Read,
                        is_folder: what == "change-folder",
                        last_used: None,
                        until_closed: false,
                    });
                }
            }
        }
        // Whatever isn't in the one form that the rules know would count for something else than it says.
        match new.kept() == *lines {
            true => Ok(new),
            false => Err("Not every line is written as Doma writes it.".into()),
        }
    }

    fn allows_more_than(&self, old: &App) -> bool {
        let (new, old) = (self.lasting(), old.lasting());
        if new.everything || old.everything {
            return !old.everything;
        }
        let rank = |app: &App, request: &_| match app.verdict(&Everywhere::default(), request) {
            Verdict::No | Verdict::EmptyFolder => 0,
            Verdict::Ask => 1,
            Verdict::Yes => 2,
        };
        let (ours, theirs) = (new.kept(), old.kept());
        let names: BTreeSet<&String> = ours.keys().chain(theirs.keys()).collect();
        let news = |name: &&&String| ours.get(**name) != theirs.get(**name);
        let news: Vec<&String> = names.iter().filter(news).copied().collect();
        let mut samples = old.samples().chain(new.samples());
        samples.any(|request| {
            news.iter().any(|line| can_decide(line, &request))
                && rank(&new, &request) > rank(&old, &request)
        })
    }
}

/// Whether a line with this name can make a difference for this request.
fn can_decide(line: &str, request: &Request) -> bool {
    let (_, thing) = parts(line);
    match request {
        _ if thing.is_empty() => true,
        Request::File { path, .. } => path::covers(thing, path),
        Request::Internet { name, ip, .. } | Request::Home { name, ip, .. } => {
            let read = Pattern::read(thing);
            read.is_ok_and(|read| read.fits(name.as_deref(), *ip).is_some())
        }
        Request::Program { program, .. } => program == thing,
        Request::Open { with, .. } => with == thing,
        _ => false,
    }
}

impl App {
    /// Without what ends with the app or came from a dialog, which would hide that a lasting answer is another one.
    fn lasting(&self) -> App {
        let mut app = self.clone();
        app.close();
        for (path, answered) in std::mem::take(&mut app.from_dialogs) {
            match answered {
                Some(may) => {
                    let of_dialog = app.files.iter_mut().filter(|line| line.path == path);
                    of_dialog.for_each(|line| line.may = may);
                }
                None => app.files.retain(|line| line.path != path),
            }
        }
        app
    }

    fn drop_line(&mut self, name: &str) {
        let (what, thing) = parts(name);
        match what {
            "everything" => self.everything = false,
            "first-start" => self.decided = false,
            "own-programs" => self.own_programs = None,
            "address" => self
                .addresses
                .retain(|l| l.until_closed || l.address != thing),
            "device" => self
                .at_home
                .retain(|l| l.until_closed || l.address != thing),
            "file" | "folder" => {
                self.files.retain(|l| l.until_closed || l.path != thing);
                self.from_dialogs.remove(thing);
            }
            "change-file" | "change-folder" => {
                self.only_read.retain(|l| l.until_closed || l.path != thing);
            }
            "open-with" => {
                for line in &mut self.open_with {
                    if line.program == thing && !line.until_closed {
                        line.answer = None;
                    }
                }
            }
            "program" | "own-program" => {
                let from = if what == "program" {
                    From::YourApps
                } else {
                    From::App
                };
                let is_it =
                    |l: &&mut Program| !l.until_closed && l.from == from && l.program == thing;
                // That it was started stays in the list.
                self.programs
                    .iter_mut()
                    .filter(is_it)
                    .for_each(|l| l.answer = None);
            }
            _ => self.levels.retain(|kind, _| kind_name(*kind) != what),
        }
    }

    /// `None`: there is no such answer.
    fn add_line(&mut self, name: &str, value: &str) -> Option<Result<(), String>> {
        let (what, thing) = parts(name);
        let address = || {
            Some(Address {
                address: thing.into(),
                allow: match value {
                    "yes" => true,
                    "no" => false,
                    _ => return None,
                },
                last_used: None,
                until_closed: false,
            })
        };
        let change = match what {
            _ if !is_known(name) => return None,
            // No line in a profile can give an app the owner's home.
            "everything" => return None,
            "first-start" => {
                self.decided = true;
                return (value == ANSWERED).then_some(Ok(()));
            }
            // After all others, see above.
            "change-file" | "change-folder" => return (value == "no").then_some(Ok(())),
            "own-programs" => Change::OwnPrograms {
                level: level(value)?,
            },
            "open-with" => Change::OpenWith {
                with: thing.into(),
                level: Some(level(value)?),
            },
            "address" => Change::Address {
                address: address()?,
            },
            "device" => Change::DeviceAtHome {
                address: address()?,
            },
            "file" | "folder" => Change::File {
                file: FileRule {
                    path: thing.into(),
                    may: may(value)?,
                    is_folder: what == "folder",
                    last_used: None,
                    until_closed: false,
                },
            },
            "program" | "own-program" => {
                let from = if what == "program" {
                    From::YourApps
                } else {
                    From::App
                };
                let known = self.programs.iter();
                let known = known.filter(|l| l.from == from && l.program == thing);
                Change::Program {
                    program: Program {
                        program: thing.into(),
                        from,
                        answer: Some(level(value)?),
                        last_started: known.filter_map(|l| l.last_started).max(),
                        until_closed: false,
                    },
                }
            }
            _ => Change::Level {
                kind: *Kind::ALL.iter().find(|kind| kind_name(**kind) == what)?,
                level: level(value)?,
            },
        };
        Some(self.apply(&[change]))
    }
}

impl Kept for Everywhere {
    fn kept(&self) -> Lines {
        let mut lines = Lines::new();
        for (is_off, what) in [
            (self.camera_off, "camera"),
            (self.microphone_off, "microphone"),
        ] {
            if is_off {
                lines.insert(what.into(), "off".into());
            }
        }
        let closed = self.closed_folders.iter();
        lines.extend(closed.map(|path| (format!("folder {path}"), "closed".into())));
        lines
    }

    fn with_lines(&self, lines: &Lines) -> Result<Everywhere, String> {
        let is = |what: &str| lines.get(what).is_some_and(|value| value == "off");
        let folders = lines.keys().filter_map(|name| name.strip_prefix("folder "));
        let new = Everywhere {
            closed_folders: folders.map(str::to_owned).collect(),
            camera_off: is("camera"),
            microphone_off: is("microphone"),
        }
        .checked()?;
        match new.kept() == *lines {
            true => Ok(new),
            false => Err("Not every line is written as Doma writes it.".into()),
        }
    }

    fn allows_more_than(&self, old: &Everywhere) -> bool {
        old.camera_off && !self.camera_off
            || old.microphone_off && !self.microphone_off
            || old.closed_folders.iter().any(|folder| !self.closes(folder))
    }
}

/// So many letters of a name are more than any list has room for.
const MOST: usize = 200;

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
