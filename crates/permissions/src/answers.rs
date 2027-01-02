//! What comes of a click.

use crate::address::Pattern;
use crate::path;
use crate::questions::{Answer, Request, Verdict};
use crate::site::site;
use crate::types::{Address, App, Everywhere, FileRule, From, Kind, Level, May, Program};

/// How long an answer counts, and for how much.
struct Rule {
    allow: bool,
    change: bool,
    until_closed: bool,
}

impl Request {
    /// What the answer for more than this one counts for, in the form of [`Answer::wider`]: the folder around a file, and the site of
    /// an address. `None`: there is nothing in between this one and everything.
    pub fn wider(&self) -> Option<String> {
        match self.tidy()? {
            Request::File { path, .. } => path::folder_around(&path),
            Request::Internet { name, .. } | Request::Home { name, .. } => {
                site(&name?).map(|site| format!("*.{site}"))
            }
            _ => None,
        }
    }

    /// The thing itself, in the form of its rule.
    fn thing(&self) -> String {
        match self {
            Request::File { path, .. } => path.clone(),
            Request::Internet { name, ip, .. } | Request::Home { name, ip, .. } => {
                match (name, ip) {
                    (Some(name), _) => name.clone(),
                    (None, Some(ip)) => Pattern::Number(*ip).to_string(),
                    (None, None) => "*".into(),
                }
            }
            Request::Program { program, .. } => program.clone(),
            Request::Open { with, .. } => with.clone(),
            _ => "*".into(),
        }
    }

    /// What a second no counts for: its name in [`App::noes`], and the rule that comes of it. `reads`: it may read this already.
    fn whole(&self, reads: bool) -> (String, String) {
        let thing = self.thing();
        let (group, whole) = match self {
            Request::File { .. } => {
                let around = path::folder_around(&thing).unwrap_or_else(|| thing.clone());
                let group = if reads { "changes" } else { "folders" };
                (group, around)
            }
            // There is no telling which numbers belong together, and an app that goes by numbers has many.
            Request::Internet { name: None, .. } => ("internet", "*.*.*.*".into()),
            Request::Internet { .. } => {
                let whole = site(&thing).map(|site| format!("*.{site}"));
                ("internet", whole.unwrap_or(thing))
            }
            // An app that looks around at home tries all of it.
            Request::Home { .. } => ("home", "*".into()),
            Request::Program {
                from: From::App, ..
            } => ("own-programs", thing),
            Request::Program { .. } => ("programs", thing),
            Request::Open { .. } => ("open-with", thing),
            Request::Screen => ("screen", thing),
            Request::Camera => ("camera", thing),
            Request::Microphone => ("microphone", thing),
            Request::Clipboard => ("clipboard", thing),
        };
        (format!("{group} {whole}"), whole)
    }
}

impl App {
    /// Turns a click into rules, and says what comes of the request. If somebody has decided about it while the question was open,
    /// that counts, and nothing changes. A question that nobody has answered doesn't come here.
    pub fn answered(&mut self, request: &Request, answer: &Answer) -> Verdict {
        let Some(request) = request.tidy() else {
            return Verdict::No;
        };
        let decided = self.verdict(&Everywhere::default(), &request);
        if decided != Verdict::Ask {
            return decided;
        }
        let mut rule = Rule {
            allow: answer.allow,
            change: answer.change,
            until_closed: answer.until_closed,
        };
        // Whoever may only read what it wants to change has a no.
        let only_reading =
            answer.allow && !answer.change && matches!(request, Request::File { change: true, .. });
        let is_no = !answer.allow || only_reading;
        let second = is_no.then(|| self.second_no(&request)).flatten();
        if answer.once && second.is_none() {
            return if is_no { Verdict::No } else { Verdict::Yes };
        }
        // Somebody who only closes the window twice hasn't said no for good.
        rule.until_closed |= is_no && answer.once;
        let chosen = answer.wider.as_deref().filter(|wider| request.is_in(wider));
        if !only_reading {
            let whole = second.as_deref().or(chosen);
            self.put(&request, whole.unwrap_or(&request.thing()), &rule);
        } else {
            self.put(&request, chosen.unwrap_or(&request.thing()), &rule);
            let no = Rule {
                allow: false,
                ..rule
            };
            self.put(&request, second.as_deref().unwrap_or(&request.thing()), &no);
        }
        if is_no { Verdict::No } else { Verdict::Yes }
    }

    /// Notes a no. If it is the second one, this is what it counts for: the same thing again, or all that both are a part of.
    fn second_no(&mut self, request: &Request) -> Option<String> {
        let (group, whole) = request.whole(self.reads(request));
        let thing = request.thing();
        let first = self.noes.insert(group.clone(), thing.clone())?;
        if first == thing {
            return Some(thing);
        }
        self.noes.remove(&group);
        Some(whole)
    }

    fn put(&mut self, request: &Request, whole: &str, rule: &Rule) {
        let &Rule {
            allow,
            until_closed,
            ..
        } = rule;
        let level = if allow { Level::Yes } else { Level::No };
        let kind = request.kind();
        match request {
            Request::File { .. } => self.put_file(request, whole, rule),
            Request::Program {
                program,
                from: From::App,
                ..
            } => match whole == "*" && !until_closed {
                true => self.own_programs = Some(level),
                // All of them until it is closed has no place of its own, so it is this one.
                false => {
                    Self::put_program(&mut self.programs, program, From::App, level, until_closed)
                }
            },
            Request::Open { with, .. } => {
                Self::put_program(
                    &mut self.open_with,
                    with,
                    From::YourApps,
                    level,
                    until_closed,
                );
            }
            _ if whole == "*" => self.put_level(kind, level, until_closed),
            Request::Internet { .. } | Request::Home { .. } => {
                let lines = self.lines_mut(kind);
                lines.retain(|line| line.address != whole);
                lines.push(Address {
                    address: whole.into(),
                    allow,
                    last_used: None,
                    until_closed,
                });
            }
            Request::Program { from, .. } => {
                Self::put_program(&mut self.programs, whole, *from, level, until_closed)
            }
            _ => self.put_level(kind, level, until_closed),
        }
    }

    fn put_level(&mut self, kind: Kind, level: Level, until_closed: bool) {
        if until_closed {
            self.for_now.insert(kind, level);
        } else {
            self.for_now.remove(&kind);
            self.levels.insert(kind, level);
        }
    }

    pub(crate) fn put_program(
        lines: &mut Vec<Program>,
        program: &str,
        from: From,
        level: Level,
        until_closed: bool,
    ) {
        let is_it = |line: &&mut Program| line.from == from && line.program == program;
        match lines.iter_mut().find(is_it) {
            Some(line) => (line.answer, line.until_closed) = (Some(level), until_closed),
            None => lines.push(Program {
                program: program.into(),
                from,
                answer: Some(level),
                last_started: None,
                until_closed,
            }),
        }
    }

    /// Whether it may read already what it wants to change. Then it goes on reading, whatever comes of the change.
    fn reads(&self, request: &Request) -> bool {
        let Request::File {
            path, is_folder, ..
        } = request
        else {
            return false;
        };
        let reads = Request::File {
            path: path.clone(),
            is_folder: *is_folder,
            change: false,
        };
        self.verdict(&Everywhere::default(), &reads) == Verdict::Yes
    }

    fn put_file(&mut self, request: &Request, whole: &str, rule: &Rule) {
        let Request::File {
            path, is_folder, ..
        } = request
        else {
            return;
        };
        let everything = whole == "*";
        if everything && (rule.change || !rule.allow) {
            let level = if rule.allow { Level::Yes } else { Level::No };
            self.put_level(Kind::Folders, level, rule.until_closed);
        }
        // Reading everything has no level of its own, so it is a line for all of Home, or for all that is outside of it.
        let whole = match everything {
            true if path.starts_with('~') => "~",
            true => "/",
            false => whole,
        };
        let reads = self.reads(request);
        // Neither a no to changing it nor what ends with the app says that the owner has answered about what a dialog brought.
        if !rule.until_closed && (rule.allow || !reads) {
            self.from_dialogs.remove(whole);
        }
        let line = |may: May| FileRule {
            path: whole.into(),
            may,
            is_folder: *is_folder || whole != path,
            last_used: None,
            until_closed: rule.until_closed,
        };
        if !rule.allow {
            match reads {
                true => put_line(&mut self.only_read, line(May::Read)),
                false if !everything => put_line(&mut self.files, line(May::No)),
                false => {}
            }
            return;
        }
        if !(everything && rule.change) {
            let may = match rule.change {
                true => May::ReadAndChange,
                false => May::Read,
            };
            // Whoever may read all of it already keeps that line.
            let known = self.file_rule(whole).map(|line| line.may);
            if rule.change || known != Some(May::Read) {
                put_line(&mut self.files, line(may));
            }
        }
        if rule.change {
            // Nothing names more than everything does.
            let whole = if everything { "" } else { whole };
            self.may_change(path, whole, rule.until_closed);
        }
    }

    /// Lines that name `path` more exactly than the new one let it be changed, too, or the new one would say nothing.
    fn may_change(&mut self, path: &str, whole: &str, until_closed: bool) {
        let counts =
            |line: &FileRule| path::covers(&line.path, path) && !path::covers(&line.path, whole);
        let longer = self.files.iter_mut().filter(|line| counts(line));
        let mut twins = Vec::new();
        for line in longer {
            if until_closed && !line.until_closed {
                twins.push(FileRule {
                    may: May::ReadAndChange,
                    until_closed,
                    ..line.clone()
                });
            } else {
                line.may = May::ReadAndChange;
            }
        }
        for twin in twins {
            put_line(&mut self.files, twin);
        }
    }

    /// The owner has chosen these for the app, in a file dialog or with **Open with**. Nobody has to be asked about them any more. The
    /// error names what no app gets, and the others count.
    pub fn chosen(&mut self, everywhere: &Everywhere, files: &[FileRule]) -> Result<(), String> {
        let mut problems = Vec::new();
        for file in files {
            let path = match path::checked(&file.path) {
                Ok(path) if everywhere.closes(&path) => {
                    problems.push(format!(
                        "\"{path}\" is in a folder that no app may use. Control Panel, App Permissions, has the list."
                    ));
                    continue;
                }
                Ok(path) => path,
                Err(problem) => {
                    problems.push(problem);
                    continue;
                }
            };
            let known = self.files.iter().find(|line| line.path == path);
            // Opening it with **Read-only** takes no right away that it has already.
            let changes = known.is_some_and(|line| line.may == May::ReadAndChange);
            let last_used = known.and_then(|line| line.last_used);
            let may = match file.may {
                May::ReadAndChange => May::ReadAndChange,
                _ if changes => May::ReadAndChange,
                _ => May::Read,
            };
            let until_closed = file.until_closed || path::is_copy(&path);
            let mut answered = self.files.iter();
            let answered = answered.find(|line| line.path == path && !line.until_closed);
            let is_folder = answered.map_or(file.is_folder, |line| line.is_folder);
            let answered = answered.map(|line| line.may);
            if !until_closed && answered != Some(may) {
                self.from_dialogs.entry(path.clone()).or_insert(answered);
            }
            put_line(
                &mut self.files,
                FileRule {
                    until_closed,
                    path,
                    may,
                    last_used,
                    is_folder,
                },
            );
        }
        match problems.is_empty() {
            true => Ok(()),
            false => Err(problems.join("\n")),
        }
    }
}

/// Adds a line in place of the same one. One that stays also takes the place of one that ends with the app.
pub(crate) fn put_line(lines: &mut Vec<FileRule>, new: FileRule) {
    lines.retain(|line| line.path != new.path || new.until_closed && !line.until_closed);
    lines.push(new);
}

impl Request {
    /// Whether this is a part of what `wider` counts for.
    fn is_in(&self, wider: &str) -> bool {
        match self {
            _ if wider == "*" => true,
            Request::File { path, .. } => {
                path::tidy(wider).as_deref() == Some(wider) && path::covers(wider, path)
            }
            Request::Internet { name, ip, .. } | Request::Home { name, ip, .. } => {
                let read = Pattern::read(wider).ok();
                // All of `*.org` belongs to nobody. Only a hand can write that.
                let read = read.filter(|read| match read {
                    Pattern::Below(site) => site.contains('.'),
                    _ => true,
                });
                read.is_some_and(|read| {
                    read.to_string() == wider && read.fits(name.as_deref(), *ip).is_some()
                })
            }
            _ => false,
        }
    }
}

impl Request {
    /// The words of an app that the question shows, and that no rule knows.
    fn exactly(&self) -> Option<&str> {
        match self {
            Request::Program { command, .. } => Some(command),
            Request::Open { target, .. } => Some(target),
            _ => None,
        }
    }

    /// Whether one question is enough for both, because it shows all that matters about the other one. The port is only for people to read.
    /// A command, an address or a file that is opened isn't: **Open** and **Allow** without **Don't ask again** count for what the owner has
    /// seen, and for nothing that an app has slipped in beside it.
    pub fn is_same_question(&self, other: &Request) -> bool {
        let changes = |request: &Request| matches!(request, Request::File { change: true, .. });
        match (self.tidy(), other.tidy()) {
            (Some(one), Some(two)) => {
                std::mem::discriminant(&one) == std::mem::discriminant(&two)
                    && one.thing() == two.thing()
                    && changes(&one) == changes(&two)
                    && one.whole(false).0 == two.whole(false).0
                    && one.exactly() == two.exactly()
            }
            _ => self == other,
        }
    }
}
