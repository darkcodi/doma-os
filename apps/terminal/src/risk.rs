//! Finds out whether a paste would download something and run it, or run something that nobody can read in it.
//!
//! It goes through the [`commands`](crate::commands) as a shell would and runs nothing. What a command writes is a text, and
//! what nobody can know before stands in there as a *mark*: a number between two zeros for something from the internet or
//! something that was written in code, and a name for a variable. So it is known where such a text ends up. In the place of a
//! command, it runs. In another place it is only a word, such as the number of a version.
//!
//! It is made for what people copy from a page, and not for somebody who has read this file and wants to get around it.

use std::collections::HashMap;

use crate::commands::{self, Command, Part, Pipeline, Redirect, Script, Word, decoded};

/// What the window says about a paste.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Risk {
    /// What does it, as it is in the paste.
    pub command: String,
    /// Where the program comes from. Nothing if it isn't from the internet.
    pub from: Vec<Source>,
    /// What was written in code, for example with `base64`.
    pub decoded: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub address: String,
    pub tool: Tool,
}

/// Some servers give a script only to these, and a page to everybody else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Curl,
    Wget,
    Other,
}

impl Source {
    /// The address, if all of it is known.
    pub fn whole(&self) -> Option<&str> {
        (!self.address.contains(MARK)).then_some(&self.address)
    }

    /// The name of the computer in it. Empty if nobody knows.
    pub fn host(&self) -> &str {
        host(&self.address)
    }
}

/// Behind the name of somebody and before the port: `https://bank.example@evil.example:80/` leads to `evil.example`.
fn host(address: &str) -> &str {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let rest = rest.split(['/', '?', '#', '\\']).next().unwrap_or_default();
    let host = rest.rsplit('@').next().unwrap_or_default();
    let host = match host.strip_prefix('[') {
        Some(number) => number.split(']').next().unwrap_or_default(),
        None => host.split(':').next().unwrap_or_default(),
    };
    if host.contains(MARK) { "" } else { host }
}

const MARK: char = '\0';
/// Nobody can say what stands here.
const UNKNOWN: &str = "\0\0";
/// In letters. A longer paste is no command that somebody copied, and only its beginning is read.
const LONGEST: usize = 1 << 20;
/// All letters that go from one command into another. A text can double itself in every line.
const MOST_WORK: usize = 16 << 20;
/// Commands inside of commands. Each takes some of the stack.
const DEEPEST: usize = 40;

/// `text` has no control characters but line breaks and tabs.
pub fn of(text: &str) -> Option<Risk> {
    let end = text
        .char_indices()
        .nth(LONGEST)
        .map_or(text.len(), |own| own.0);
    let text = &text[..end];
    // In `zsh`, `#` begins no comment when somebody types it.
    [true, false].into_iter().find_map(|comments| {
        let mut world = World {
            work: MOST_WORK,
            ..World::default()
        };
        world.run(&commands::read(text, comments), "");
        world.risk(text)
    })
}

/// Something that nobody can read in the paste.
#[derive(Debug, Clone, Default)]
struct Origin {
    from: Vec<Source>,
    /// What it is, if it was only written in code.
    text: Option<String>,
    /// Where the line begins that made it.
    since: usize,
}

#[derive(Default)]
struct World {
    variables: HashMap<String, String>,
    /// By their name without the folder, because `cd` and `mv` are between a download and its start.
    files: HashMap<String, String>,
    /// The marks of an archive that was unpacked. Nobody knows which files were in it.
    unpacked: String,
    origins: Vec<Origin>,
    /// Which of them run, and where the line ends that does it.
    found: Vec<(usize, usize)>,
    work: usize,
    /// How many commands are around this one.
    depth: usize,
    /// The line that runs now.
    line: (usize, usize),
}

/// A word that a command gets.
#[derive(Clone, Default)]
struct Given<'a> {
    text: String,
    /// It is the name of a file with this in it.
    file: Option<String>,
    /// It is the name of a file that goes to these commands.
    into: Option<&'a Script>,
}

fn is_shell(name: &str) -> bool {
    [
        "sh", "bash", "zsh", "fish", "dash", "ash", "ksh", "mksh", "yash", "tcsh", "csh", "nu",
        "elvish", "xonsh", "brush", "osh",
    ]
    .contains(&name)
}

/// Programs that start the one behind them: which of their short options take a word, and how many words come before it.
const STARTERS: [(&str, &str, usize); 27] = [
    ("sudo", "ugpCThURDrt", 0),
    ("doas", "uC", 0),
    ("run0", "uD", 0),
    ("pkexec", "", 0),
    ("env", "uCS", 0),
    ("command", "", 0),
    ("builtin", "", 0),
    ("exec", "a", 0),
    ("nohup", "", 0),
    ("setsid", "", 0),
    ("nice", "n", 0),
    ("ionice", "cnp", 0),
    ("chrt", "", 1),
    ("taskset", "", 1),
    ("stdbuf", "ioe", 0),
    ("unbuffer", "", 0),
    ("timeout", "ks", 1),
    ("chroot", "", 1),
    ("xargs", "IadEnPsL", 0),
    ("busybox", "", 0),
    ("toybox", "", 0),
    ("noglob", "", 0),
    ("nocorrect", "", 0),
    ("systemd-run", "upMH", 0),
    ("systemd-inhibit", "", 0),
    ("torsocks", "", 0),
    ("proxychains", "f", 0),
];
/// Programs that run a command somewhere else, in the middle of their own words.
const CARRIERS: [&str; 17] = [
    "docker",
    "podman",
    "nerdctl",
    "kubectl",
    "distrobox",
    "toolbox",
    "flatpak",
    "flatpak-spawn",
    "lxc",
    "incus",
    "nsenter",
    "machinectl",
    "wsl",
    "nix",
    "nix-shell",
    "script",
    "watch",
];
const DECLARING: [&str; 6] = ["export", "declare", "local", "readonly", "typeset", "let"];
/// Languages, and the short options behind which they get a program as a word.
const LANGUAGES: [(&str, &str); 12] = [
    ("python", "c"),
    ("python2", "c"),
    ("python3", "c"),
    ("pypy3", "c"),
    ("perl", "eE"),
    ("ruby", "e"),
    ("node", "ep"),
    ("nodejs", "ep"),
    ("bun", "ep"),
    ("lua", "e"),
    ("php", "r"),
    ("osascript", "e"),
];
/// They make another text of what they get. If all of that is in the paste, they do it to hide something.
const CHANGING: [&str; 14] = [
    "rev", "tr", "sed", "gunzip", "gzip", "zcat", "bunzip2", "bzip2", "bzcat", "unxz", "xz",
    "xzcat", "uudecode", "openssl",
];
const UNPACKING: [&str; 7] = ["tar", "bsdtar", "unzip", "7z", "7za", "ar", "cpio"];

impl World {
    fn risk(&self, text: &str) -> Option<Risk> {
        // Nobody writes so much by accident that this gives up.
        if self.work == 0 && self.found.is_empty() {
            return Some(Risk {
                command: text.trim().into(),
                from: Vec::new(),
                decoded: None,
            });
        }
        let origins = || self.found.iter().map(|(number, _)| &self.origins[*number]);
        let first = origins().map(|own| own.since).min()?;
        let last = self.found.iter().map(|(_, to)| *to).max()?;
        let mut from: Vec<Source> = Vec::new();
        for source in origins().flat_map(|own| &own.from) {
            if !from.contains(source) {
                from.push(source.clone());
            }
        }
        Some(Risk {
            command: text.chars().take(last).skip(first).collect(),
            from,
            decoded: origins().find_map(|own| own.text.clone()),
        })
    }

    // --- Marks ------------------------------------------------------------------------------------------------------

    fn mark(&mut self, origin: Origin) -> String {
        self.origins.push(Origin {
            since: self.line.0,
            ..origin
        });
        format!("{MARK}{}{MARK}", self.origins.len() - 1)
    }

    /// What was only written in code is as readable as anything else, for a command that gets it as a word.
    fn plain(&self, text: &str) -> String {
        if !text.contains(MARK) {
            return text.to_string();
        }
        let mut plain = String::new();
        for (at, part) in text.split(MARK).enumerate() {
            let known =
                (at % 2 == 1).then(|| self.origins.get(part.parse::<usize>().ok()?)?.text.as_ref());
            match known {
                None => plain.push_str(part),
                Some(Some(known)) => plain.push_str(known),
                Some(None) => plain.push_str(&format!("{MARK}{part}{MARK}")),
            }
        }
        plain
    }

    /// Runs this text as commands.
    fn runs(&mut self, text: &str, input: &str) {
        if self.depth < DEEPEST && self.work > 0 {
            // Reading takes longer than copying.
            self.work = self.work.saturating_sub(16 * text.len());
            self.run(&commands::read(text, true), input);
        }
    }

    /// Something that nobody can read is in the place of a command, or of a whole program.
    fn starts(&mut self, mark: &str, input: &str) {
        for number in numbers(mark).collect::<Vec<_>>() {
            let Some(origin) = self.origins.get(number) else {
                continue;
            };
            self.found.push((number, self.line.1));
            if let Some(text) = origin.text.clone() {
                self.runs(&text, input);
            }
        }
    }

    // --- Commands ---------------------------------------------------------------------------------------------------

    /// Says what they write.
    fn run(&mut self, script: &Script, input: &str) -> String {
        let mut all = String::new();
        for line in script {
            if self.work == 0 || self.depth >= DEEPEST {
                break;
            }
            // What is inside of a command belongs to its line.
            if self.depth == 0 {
                self.line = (line.from, line.to);
            }
            self.depth += 1;
            let wrote = self.one(line, input);
            self.depth -= 1;
            all = self.fits(all + &wrote);
        }
        all
    }

    fn one(&mut self, line: &Pipeline, input: &str) -> String {
        let mut goes = input.to_string();
        for command in &line.commands {
            self.work = self.work.saturating_sub(1 + goes.len());
            goes = self.command(command, &goes);
        }
        goes
    }

    fn fits(&self, text: String) -> String {
        if text.len() <= LONGEST {
            text
        } else {
            marks_of(&text)
        }
    }

    fn command(&mut self, command: &Command, input: &str) -> String {
        let mut input = input.to_string();
        for redirect in &command.redirects {
            match redirect {
                Redirect::From(word) => {
                    let own = self.given(word).pop().unwrap_or_default();
                    if !is_input(&own.text) {
                        input = self.inside(&own);
                    }
                }
                Redirect::Text(word) => input = self.whole(word) + "\n",
                // `bash >& /dev/tcp/…` also gets its commands from there.
                Redirect::Into(word) => {
                    let name = self.whole(word);
                    if name.starts_with("/dev/tcp/") || name.starts_with("/dev/udp/") {
                        input = self.file(&name).unwrap_or_default();
                    }
                }
            }
        }
        let mut wrote = match &command.group {
            Some(group) => self.run(group, &input),
            None => self.simple(&command.words, &input),
        };
        for redirect in &command.redirects {
            let Redirect::Into(word) = redirect else {
                continue;
            };
            for own in self.given(word) {
                if let Some(script) = own.into {
                    self.run(script, &wrote);
                } else if own.text.starts_with("/dev/") {
                    // The screen, or nowhere.
                    continue;
                } else {
                    self.save(&own.text, &wrote);
                }
                wrote = String::new();
            }
        }
        wrote
    }

    /// A command with its words, without where it writes to.
    fn simple(&mut self, words: &[Word], input: &str) -> String {
        let mut words = words;
        while let Some((name, value)) = words.first().and_then(assigned) {
            let value = self.whole(&value);
            self.variables.insert(name, value);
            words = &words[1..];
        }
        let Some(first) = words.first() else {
            return String::new();
        };
        if let [piece] = first.as_slice()
            && let Part::Text(name) = &piece.part
            && DECLARING.contains(&name.as_str())
        {
            for (name, value) in words[1..].iter().filter_map(assigned) {
                let value = self.whole(&value);
                self.variables.insert(name, value);
            }
            return String::new();
        }
        let given: Vec<Given> = words.iter().flat_map(|word| self.given(word)).collect();
        let wrote = self.program(&given, input);
        for script in given.iter().filter_map(|own| own.into) {
            self.run(script, &format!("{input}{wrote}"));
        }
        wrote
    }

    /// The words that a word becomes. What a command writes is several ones, unless it is in quotes.
    fn given<'a>(&mut self, word: &'a Word) -> Vec<Given<'a>> {
        if let [piece] = word.as_slice() {
            match &piece.part {
                Part::From(script) => {
                    return vec![Given {
                        text: UNKNOWN.into(),
                        file: Some(self.run(script, "")),
                        into: None,
                    }];
                }
                Part::Into(script) => {
                    return vec![Given {
                        text: UNKNOWN.into(),
                        file: None,
                        into: Some(script),
                    }];
                }
                _ => {}
            }
        }
        let (mut given, mut now) = (Vec::new(), None::<String>);
        for piece in word {
            let text = self.value(&piece.part);
            self.work = self.work.saturating_sub(text.len());
            if piece.quoted || matches!(piece.part, Part::Text(_)) {
                now.get_or_insert_default().push_str(&text);
                continue;
            }
            for (at, part) in text.split(char::is_whitespace).enumerate() {
                if at > 0 {
                    given.extend(now.take());
                }
                if !part.is_empty() {
                    now.get_or_insert_default().push_str(part);
                }
            }
        }
        given.extend(now);
        let given = given.into_iter().map(|text| Given {
            text: self.fits(text),
            ..Given::default()
        });
        given.collect()
    }

    /// The same as a single one.
    fn whole(&mut self, word: &Word) -> String {
        let mut text = String::new();
        for piece in word {
            text += &self.value(&piece.part);
        }
        self.work = self.work.saturating_sub(text.len());
        self.fits(text)
    }

    fn value(&mut self, part: &Part) -> String {
        match part {
            Part::Text(text) => text.clone(),
            Part::Variable(name) => match self.variables.get(name) {
                Some(value) => value.clone(),
                None if name == "IFS" => " ".into(),
                None if name == "SHELL" => "sh".into(),
                // `$1`. The marks of origins look the same.
                None if name.starts_with(|sign: char| sign.is_ascii_digit()) => UNKNOWN.into(),
                None => format!("{MARK}{name}{MARK}"),
            },
            Part::Output(script) => {
                let wrote = self.run(script, "");
                wrote.trim_end_matches('\n').to_string()
            }
            Part::From(_) | Part::Into(_) => UNKNOWN.into(),
        }
    }

    // --- Files ------------------------------------------------------------------------------------------------------

    fn save(&mut self, name: &str, text: &str) {
        if !text.is_empty() {
            // Also instead of what was in there. It could have run before that.
            let old = self.files.remove(base(name)).unwrap_or_default();
            let text = self.fits(old + text);
            self.files.insert(base(name).into(), text);
        }
    }

    fn file(&mut self, name: &str) -> Option<String> {
        let place = name
            .strip_prefix("/dev/tcp/")
            .or_else(|| name.strip_prefix("/dev/udp/"));
        if let Some(place) = place {
            let host = place.split('/').next().unwrap_or_default();
            return Some(self.loaded([host.to_string()], Tool::Other));
        }
        self.files.get(base(name)).cloned()
    }

    /// What is in the file with this name. A mark of its own if nobody knows.
    fn inside(&mut self, own: &Given) -> String {
        match &own.file {
            Some(file) => file.clone(),
            None => {
                let name = self.plain(&own.text);
                self.file(&name).unwrap_or_else(|| UNKNOWN.into())
            }
        }
    }

    /// From these addresses. Nothing if they are all on this computer.
    fn loaded(&mut self, addresses: impl IntoIterator<Item = String>, tool: Tool) -> String {
        let is_far = |address: &String| {
            let host = host(address).to_lowercase();
            let is_near = host == "localhost"
                || host.starts_with("127.")
                || host == "::1"
                || host == "0.0.0.0";
            !is_near && !address.to_lowercase().starts_with("file:")
        };
        let from: Vec<Source> = addresses
            .into_iter()
            .filter(is_far)
            .take(8)
            .map(|address| Source { address, tool })
            .collect();
        if from.is_empty() {
            return UNKNOWN.into();
        }
        self.mark(Origin {
            from,
            ..Origin::default()
        })
    }

    // --- Programs ---------------------------------------------------------------------------------------------------

    fn program(&mut self, given: &[Given], input: &str) -> String {
        let mut given = given.to_vec();
        let mut takes_words = false;
        let name = loop {
            let Some(first) = given.first() else {
                // `sudo -s` and `sudo su` are shells.
                self.runs(input, "");
                return String::new();
            };
            if begins_with_origin(&first.text) {
                let mark = first.text.clone();
                self.starts(&mark, input);
                return UNKNOWN.into();
            }
            let name = base(&first.text).to_string();
            let Some((_, valued, before)) = STARTERS.iter().find(|own| own.0 == name) else {
                break name;
            };
            takes_words |= name == "xargs";
            let mut at = options(&given[1..], valued) + 1;
            // `env NAME=value`, which `sudo` takes, too.
            while given.get(at).is_some_and(|own| is_assignment(&own.text)) {
                at += 1;
            }
            let is_shell = name == "sudo" || name == "doas" || name == "run0";
            given.drain(..(at + before).min(given.len()));
            if given.is_empty() && !is_shell {
                return UNKNOWN.into();
            }
        };
        // `xargs sh -c` runs what comes in, and `xargs sh -c 'wget {}'` only takes it as a word.
        let runs_words = takes_words
            && given.last().is_some_and(|own| {
                ["-c", "{}"].contains(&own.text.as_str()) || is_shell(base(&own.text))
            });
        if takes_words {
            // Each line that comes in is a word behind the others.
            let more = input.split_whitespace().map(|text| Given {
                text: text.into(),
                ..Given::default()
            });
            given.extend(more.take(64));
        }
        let (own, given) = given.split_first().expect("there is a program");
        // A file by its path, whatever it is called. A name alone is a program from somewhere else, unless it was downloaded.
        let is_path = own.text.contains('/');
        let file = self
            .file(&own.text)
            .or_else(|| self.unpacked_file(&own.text).filter(|_| is_path));
        if let Some(file) = file.filter(|file| is_path || !marks_of(file).is_empty()) {
            self.runs(&file, input);
            return UNKNOWN.into();
        }
        match name.as_str() {
            shell if is_shell(shell) => {
                if runs_words && begins_with_origin(input) {
                    self.starts(input, "");
                }
                self.shell(given, input);
                UNKNOWN.into()
            }
            "su" | "runuser" => {
                let code = given
                    .iter()
                    .position(|own| own.text == "-c" || own.text == "--command");
                match code.and_then(|at| given.get(at + 1)) {
                    Some(code) => self.runs(&code.text.clone(), input),
                    None => self.runs(input, ""),
                }
                UNKNOWN.into()
            }
            "eval" => {
                self.runs(&joined(given), input);
                UNKNOWN.into()
            }
            "ssh" => {
                let at = options(given, "BbcDEeFIiJLlmOoPpQRSWw") + 1;
                match given.get(at..) {
                    Some(code @ [_, ..]) => self.runs(&joined(code), input),
                    _ => self.runs(input, ""),
                }
                UNKNOWN.into()
            }
            // Without a file, that of `fish` takes what comes in.
            "source" | "." => {
                let text = match given.first() {
                    Some(own) if !is_input(&own.text) => self.inside(own),
                    _ => input.to_string(),
                };
                self.runs(&text, input);
                UNKNOWN.into()
            }
            "curl" | "curlie" => self.curl(given),
            "wget" | "wget2" => self.wget(given),
            "aria2c" | "axel" | "fetch" | "http" | "https" | "xh" | "lynx" | "w3m" | "GET"
            | "nc" | "ncat" | "netcat" => self.other_download(&name, given),
            "echo" => echoed(given),
            "printf" => printed(given),
            "base64" | "gbase64" | "base32" | "basenc" | "xxd" => self.decode(&name, given, input),
            "openssl"
                if given
                    .iter()
                    .any(|own| ["base64", "-base64", "-a"].contains(&own.text.as_str())) =>
            {
                self.decode("base64", given, input)
            }
            "cat" | "bat" => {
                let files: Vec<&Given> = given
                    .iter()
                    .filter(|own| own.file.is_some() || !own.text.starts_with('-'))
                    .collect();
                match files.is_empty() {
                    true => input.into(),
                    false => files.into_iter().map(|own| self.inside(own)).collect(),
                }
            }
            "tee" => {
                for own in given.iter().filter(|own| !own.text.starts_with('-')) {
                    self.save(&own.text, input);
                }
                input.into()
            }
            "read" | "mapfile" | "readarray" => {
                for own in given.iter().filter(|own| !own.text.starts_with('-')) {
                    self.variables
                        .insert(own.text.clone(), input.trim_end().into());
                }
                String::new()
            }
            "for" | "select" => {
                if let Some((name, [_, among @ ..])) = given.split_first() {
                    self.variables.insert(name.text.clone(), joined(among));
                }
                String::new()
            }
            "mv" | "cp" | "ln" | "install" | "rsync" => {
                if let Some((to, from)) = given.split_last() {
                    let moved: String =
                        from.iter().filter_map(|own| self.file(&own.text)).collect();
                    if self.files.get(base(&to.text)) != Some(&moved) {
                        self.save(&to.text, &moved);
                    }
                }
                String::new()
            }
            "which" => joined(given),
            "cd" | "chmod" | "chown" | "mkdir" | "rm" | "set" | "test" | "[" | "[[" | "sleep"
            | "exit" | "case" => String::new(),
            unpacks if UNPACKING.contains(&unpacks) => {
                let marks = self.passed(given, input);
                self.unpacked += &marks_of(&marks);
                marks
            }
            other => {
                if CARRIERS.contains(&other) {
                    self.carried(given, input);
                }
                let language =
                    other.trim_end_matches(|sign: char| sign.is_ascii_digit() || sign == '.');
                let language = LANGUAGES
                    .iter()
                    .find(|(name, _)| *name == other || !language.is_empty() && *name == language);
                if let Some((name, valued)) = language {
                    self.language(name, valued, given, input);
                    return UNKNOWN.into();
                }
                if other == "deno" && given.first().is_some_and(|own| own.text == "run") {
                    let address = given.iter().find(|own| own.text.contains("://"));
                    if let Some(address) = address {
                        let mark = self.loaded([address.text.clone()], Tool::Other);
                        self.starts(&mark, input);
                    }
                }

                let is_changed =
                    CHANGING.contains(&other) && !input.trim().is_empty() && !input.contains(MARK);
                if is_changed {
                    return self.mark(Origin::default());
                }
                self.passed(given, input)
            }
        }
    }

    /// A program that does something with a text. Nobody knows what comes out, only where it is from.
    fn passed(&mut self, given: &[Given], input: &str) -> String {
        let mut marks = marks_of(input);
        for own in given {
            marks += &marks_of(&self.inside(own));
        }
        if marks.is_empty() {
            UNKNOWN.into()
        } else {
            marks
        }
    }

    /// A file that may come from an archive. Those that belong to the system don't.
    fn unpacked_file(&self, name: &str) -> Option<String> {
        let is_there = !name.starts_with('/') || name.starts_with("/tmp/");
        (is_there && !self.unpacked.is_empty()).then(|| self.unpacked.clone())
    }

    fn shell(&mut self, given: &[Given], input: &str) {
        let (mut takes_code, mut takes_input, mut at) = (false, false, 0);
        while let Some(own) = given.get(at).filter(|own| own.file.is_none()) {
            at += 1;
            match own.text.strip_prefix(['-', '+']) {
                Some("" | "-") => break,
                Some("-command") => takes_code = true,
                Some("-rcfile" | "-init-file") => {
                    if let Some(own) = given.get(at) {
                        let text = self.inside(own);
                        self.runs(&text, input);
                    }
                    at += 1;
                }
                Some(long) if long.starts_with('-') => {}
                Some(short) => {
                    takes_code |= short.contains('c');
                    takes_input |= short.contains('s');
                    // `-eo pipefail`
                    at += usize::from(short.contains(['o', 'O']));
                }
                None => {
                    at -= 1;
                    break;
                }
            }
        }
        let text = match given.get(at) {
            Some(own) if takes_code => own.text.clone(),
            Some(own) if !takes_input && !is_input(&own.text) => match self.inside(own) {
                unknown if unknown == UNKNOWN => self.unpacked_file(&own.text).unwrap_or_default(),
                file => file,
            },
            _ if takes_code => String::new(),
            _ => input.to_string(),
        };
        self.runs(&text, input);
    }

    /// `python`, `perl` and others. What they get is no shell script, so only all of it counts.
    fn language(&mut self, name: &str, valued: &str, given: &[Given], input: &str) {
        let mut at = 0;
        let mut text = None;
        while let Some(own) = given.get(at).filter(|own| own.file.is_none()) {
            let Some(short) = own.text.strip_prefix('-').filter(|short| !short.is_empty()) else {
                break;
            };
            at += 1;
            // Behind `--` come the words for a program that `php` reads from what comes in.
            if short == "-" && name == "php" {
                at = given.len();
            } else if short.starts_with(['-', 'M', 'I', 'W', 'X'])
                || name == "ruby" && short.starts_with('r')
            {
                continue;
            } else if name.starts_with("py") && short.starts_with('m') {
                return;
            } else if short.contains(|sign| valued.contains(sign)) {
                text = Some(
                    given
                        .get(at)
                        .map_or(String::new(), |own| self.plain(&own.text)),
                );
                if let Some(own) = given.get(at).filter(|own| begins_with_origin(&own.text)) {
                    return self.starts(&own.text.clone(), "");
                }
                break;
            }
        }
        if let Some(code) = text {
            return self.code(&code);
        }
        let text = match given.get(at) {
            Some(own) if !is_input(&own.text) => match self.inside(own) {
                unknown if unknown == UNKNOWN => self.unpacked_file(&own.text).unwrap_or_default(),
                file => file,
            },
            _ => input.to_string(),
        };
        if begins_with_origin(&text) {
            self.starts(&text, "");
        } else {
            self.code(&text);
        }
    }

    /// A program of another language in the paste itself. Nobody reads it here, but one that runs a text and has an address or
    /// `base64` in it does what this is about.
    fn code(&mut self, code: &str) {
        let runs = [
            "exec(",
            "eval(",
            "system(",
            "popen(",
            "subprocess",
            "execSync(",
        ];
        if !runs.iter().any(|word| code.contains(word)) {
            return;
        }
        let address = code.find("https://").or_else(|| code.find("http://"));
        let mark = if let Some(at) = address {
            let ends = |sign: char| sign.is_whitespace() || "'\"`)<>;".contains(sign);
            let address = code[at..].split(ends).next().unwrap_or_default();
            self.loaded([address.to_string()], Tool::Other)
        } else if ["b64decode", "decode_base64", "base64_decode", "atob("]
            .iter()
            .any(|word| code.contains(word))
        {
            self.mark(Origin::default())
        } else {
            return;
        };
        self.starts(&mark, "");
    }

    /// `docker exec shop sh -c …`
    fn carried(&mut self, given: &[Given], input: &str) {
        let inner = given.iter().position(|own| is_shell(base(&own.text)));
        if let Some(at) = inner {
            return self.shell(&given[at + 1..], input);
        }
        let code = given
            .iter()
            .position(|own| ["--run", "--command", "-c"].contains(&own.text.as_str()));
        if let Some(code) = code.and_then(|at| given.get(at + 1..)) {
            self.runs(&joined(code), input);
        }
    }

    // --- Downloads --------------------------------------------------------------------------------------------------

    fn curl(&mut self, given: &[Given]) -> String {
        const VALUED: &str = "ACDEFHKPQTUXYbcdemortuwxyz";
        const LONG: [&str; 40] = [
            "output",
            "output-dir",
            "header",
            "proxy-header",
            "data",
            "data-raw",
            "data-binary",
            "data-urlencode",
            "json",
            "user-agent",
            "referer",
            "user",
            "proxy",
            "proxy-user",
            "request",
            "max-time",
            "connect-timeout",
            "retry",
            "retry-delay",
            "retry-max-time",
            "cacert",
            "capath",
            "cert",
            "key",
            "cookie",
            "cookie-jar",
            "form",
            "range",
            "resolve",
            "connect-to",
            "write-out",
            "config",
            "interface",
            "limit-rate",
            "max-redirs",
            "proto",
            "proto-redir",
            "tls-max",
            "ciphers",
            "max-filesize",
        ];
        let words: Vec<String> = given.iter().map(|own| self.plain(&own.text)).collect();
        let (mut addresses, mut to, mut keeps_name) = (Vec::new(), Vec::new(), false);
        let mut words = words.into_iter();
        while let Some(word) = words.next() {
            if let Some(long) = word.strip_prefix("--") {
                match long {
                    "url" => addresses.extend(words.next()),
                    "output" => to.extend(words.next()),
                    "remote-name" | "remote-name-all" => keeps_name = true,
                    _ if LONG.contains(&long) => _ = words.next(),
                    _ => {}
                }
            } else if let Some(short) = word.strip_prefix('-').filter(|short| !short.is_empty()) {
                for (at, sign) in short.char_indices() {
                    keeps_name |= sign == 'O';
                    if VALUED.contains(sign) {
                        let rest = &short[at + sign.len_utf8()..];
                        let value = match rest {
                            "" => words.next(),
                            rest => Some(rest.to_string()),
                        };
                        if sign == 'o' {
                            to.extend(value);
                        }
                        break;
                    }
                }
            } else {
                addresses.push(word);
            }
        }
        let addresses = only_addresses(addresses);
        if keeps_name {
            to.extend(addresses.iter().map(|own| own_name(own)));
        }
        self.fetched(addresses, Tool::Curl, to)
    }

    fn wget(&mut self, given: &[Given]) -> String {
        const VALUED: &str = "OPoaeitTwQUlADRBI";
        let words: Vec<String> = given.iter().map(|own| self.plain(&own.text)).collect();
        let (mut addresses, mut to) = (Vec::new(), Vec::new());
        let mut words = words.into_iter();
        while let Some(word) = words.next() {
            if let Some(long) = word.strip_prefix("--") {
                match long.split_once('=') {
                    Some(("output-document", name)) => to.push(name.to_string()),
                    None if long == "output-document" => to.extend(words.next()),
                    None if long == "header" || long == "user-agent" => _ = words.next(),
                    _ => {}
                }
            } else if let Some(short) = word.strip_prefix('-').filter(|short| !short.is_empty()) {
                // `-nv`, `-nc` and others are two letters each.
                let short = short
                    .strip_prefix('n')
                    .map_or(short, |rest| rest.get(1..).unwrap_or(""));
                for (at, sign) in short.char_indices() {
                    if VALUED.contains(sign) {
                        let rest = &short[at + sign.len_utf8()..];
                        let value = match rest {
                            "" => words.next(),
                            rest => Some(rest.to_string()),
                        };
                        if sign == 'O' {
                            to.extend(value);
                        }
                        break;
                    }
                }
            } else {
                addresses.push(word);
            }
        }
        let addresses = only_addresses(addresses);
        if to.is_empty() {
            to.extend(addresses.iter().map(|own| own_name(own)));
        }
        self.fetched(addresses, Tool::Wget, to)
    }

    fn other_download(&mut self, name: &str, given: &[Given]) -> String {
        let words: Vec<String> = given.iter().map(|own| self.plain(&own.text)).collect();
        let names_file =
            |flag: &str| ["-o", "--out", "--output", "--output-document"].contains(&flag);
        let named = words.iter().position(|word| names_file(word));
        let named = named.and_then(|at| words.get(at + 1));
        let is_named = |word: &&String| Some(*word) == named;
        let addresses = words
            .iter()
            .filter(|word| !word.starts_with('-') && !is_named(word));
        let addresses = only_addresses(addresses.cloned().collect());
        let to = match named {
            None if ["aria2c", "axel", "fetch"].contains(&name) => {
                addresses.iter().map(|own| own_name(own)).collect()
            }
            named => named.into_iter().cloned().collect(),
        };
        self.fetched(addresses, Tool::Other, to)
    }

    fn fetched(&mut self, addresses: Vec<String>, tool: Tool, to: Vec<String>) -> String {
        let mark = self.loaded(addresses, tool);
        let is_file = |name: &String| name != "-" && !name.starts_with("/dev/");
        let files: Vec<String> = to.into_iter().filter(is_file).collect();
        files.iter().for_each(|name| self.save(name, &mark));
        if files.is_empty() {
            mark
        } else {
            String::new()
        }
    }

    // --- Written in code --------------------------------------------------------------------------------------------

    fn decode(&mut self, name: &str, given: &[Given], input: &str) -> String {
        let is_xxd = name == "xxd";
        let decodes = |own: &Given| match own.text.strip_prefix('-') {
            Some("-decode") => true,
            Some(long) if long.starts_with('-') => false,
            Some(short) if is_xxd => short.contains('r'),
            Some(short) => short.contains(['d', 'D']),
            None => false,
        };
        let is_named = |own: &&Given| {
            own.file.is_some()
                || !own.text.starts_with('-') && !["enc", "base64"].contains(&own.text.as_str())
        };
        let input = match given.iter().find(is_named) {
            Some(own) => self.inside(own),
            None => input.into(),
        };
        let marks = marks_of(&input);
        if !given.iter().any(decodes) || !marks.is_empty() {
            return if marks.is_empty() {
                UNKNOWN.into()
            } else {
                marks
            };
        }
        let input = self.plain(&input);
        if input.contains(MARK) || input.trim().is_empty() {
            return UNKNOWN.into();
        }
        let bytes = match name {
            "xxd" => from_hex(&input),
            "base32" | "basenc" => None,
            _ => from_base64(&input),
        };
        let text = bytes.and_then(|bytes| String::from_utf8(bytes).ok());
        self.mark(Origin {
            // Nobody writes a zero into a script, and it has a meaning here.
            text: text.map(|text| text.replace(MARK, "")),
            ..Origin::default()
        })
    }
}

/// `NAME=value` at the beginning of a command: the name, and the rest of the word.
fn assigned(word: &Word) -> Option<(String, Word)> {
    let (first, rest) = word.split_first()?;
    let Part::Text(text) = &first.part else {
        return None;
    };
    if first.quoted || !is_assignment(text) {
        return None;
    }
    let (name, value) = text.split_once('=')?;
    let mut word = vec![commands::Piece {
        part: Part::Text(value.into()),
        quoted: false,
    }];
    word.extend_from_slice(rest);
    Some((name.trim_end_matches('+').into(), word))
}

fn is_assignment(word: &str) -> bool {
    let name = word
        .split_once('=')
        .map(|(name, _)| name.trim_end_matches('+'));
    name.is_some_and(|name| {
        !name.is_empty()
            && !name.starts_with(|sign: char| sign.is_ascii_digit())
            && name
                .chars()
                .all(|sign| sign.is_ascii_alphanumeric() || sign == '_')
    })
}

/// How many words at the beginning are options, with those that belong to them.
fn options(given: &[Given], valued: &str) -> usize {
    let mut at = 0;
    while let Some(own) = given.get(at) {
        let Some(short) = own.text.strip_prefix('-') else {
            break;
        };
        at += 1;
        if short == "-" {
            break;
        }
        // The word stands behind the last letter, or belongs to it already: `-n1`.
        let takes = |sign: char| valued.contains(sign);
        at +=
            usize::from(!short.starts_with('-') && short.find(takes) == short.len().checked_sub(1));
    }
    at.min(given.len())
}

/// What stands for what the program before has written.
fn is_input(name: &str) -> bool {
    ["-", "/dev/stdin", "/dev/fd/0", "/proc/self/fd/0"].contains(&name)
}

fn joined(given: &[Given]) -> String {
    let words: Vec<&str> = given.iter().map(|own| own.text.as_str()).collect();
    words.join(" ")
}

/// The name without the folder.
fn base(path: &str) -> &str {
    let path = path.trim_end_matches('/');
    path.rsplit('/').next().unwrap_or(path)
}

/// The numbers of the origins in a text.
fn numbers(text: &str) -> impl Iterator<Item = usize> {
    let marks = text.split(MARK).skip(1).step_by(2);
    marks.filter_map(|mark| mark.parse().ok())
}

fn begins_with_origin(text: &str) -> bool {
    text.trim_start().starts_with(MARK) && {
        let mark = text.trim_start()[1..].split(MARK).next();
        mark.is_some_and(|mark| mark.parse::<usize>().is_ok())
    }
}

/// Only the origins of a text, each of them once.
fn marks_of(text: &str) -> String {
    let mut seen = Vec::new();
    for number in numbers(text) {
        if !seen.contains(&number) && seen.len() < 16 {
            seen.push(number);
        }
    }
    seen.iter()
        .map(|number| format!("{MARK}{number}{MARK}"))
        .collect()
}

/// Those that look like one, if there are some. An option that nobody knows here could take a word as well.
fn only_addresses(words: Vec<String>) -> Vec<String> {
    let has = |sign: &str| words.iter().any(|word| word.contains(sign));
    let sign = ["://", ".", "\0"].into_iter().find(|sign| has(sign));
    let is_one = |word: &String| sign.is_some_and(|sign| word.contains(sign));
    words.iter().filter(|word| is_one(word)).cloned().collect()
}

/// What a download is called if nobody says so.
fn own_name(address: &str) -> String {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let path = rest.split(['?', '#']).next().unwrap_or_default();
    match path.split_once('/').map(|(_, path)| base(path)) {
        Some(name) if !name.is_empty() => name.into(),
        _ => "index.html".into(),
    }
}

fn echoed(given: &[Given]) -> String {
    let is_option = |own: &&Given| {
        let short = own.text.strip_prefix('-').unwrap_or_default();
        !short.is_empty() && short.chars().all(|sign| "neE".contains(sign))
    };
    let options = given.iter().take_while(is_option).count();
    let is_coded = given[..options].iter().any(|own| own.text.contains('e'));
    let text = joined(&given[options..]);
    if is_coded {
        decoded(&text)
    } else {
        text + "\n"
    }
}

fn printed(given: &[Given]) -> String {
    let given = match given.first() {
        Some(own) if own.text == "--" => &given[1..],
        _ => given,
    };
    let Some((form, words)) = given.split_first() else {
        return String::new();
    };
    let form = decoded(&form.text);
    let mut words = words.iter();
    let mut text = String::new();
    loop {
        let before = words.len();
        let mut signs = form.chars();
        while let Some(sign) = signs.next() {
            if sign != '%' {
                text.push(sign);
                continue;
            }
            match signs.find(|sign| sign.is_alphabetic() || *sign == '%') {
                Some('%') | None => text.push('%'),
                Some('b') => text += &words.next().map_or(String::new(), |own| decoded(&own.text)),
                Some(_) => text += words.next().map_or("", |own| own.text.as_str()),
            }
        }
        // It begins again while there are words left.
        if words.len() == 0 || words.len() == before || text.len() > LONGEST {
            return text;
        }
    }
}

/// Also without its end, and whatever stands in between.
fn from_base64(text: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3);
    let (mut held, mut bits) = (0u32, 0);
    for sign in text.bytes().filter(|sign| !sign.is_ascii_whitespace()) {
        let value = match sign {
            b'A'..=b'Z' => sign - b'A',
            b'a'..=b'z' => sign - b'a' + 26,
            b'0'..=b'9' => sign - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            _ => return None,
        };
        held = held << 6 | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((held >> bits) as u8);
            held &= (1 << bits) - 1;
        }
    }
    (!bytes.is_empty()).then_some(bytes)
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    let digits: Vec<u8> = text
        .chars()
        .filter(|sign| !sign.is_whitespace())
        .map(|sign| sign.to_digit(16).map(|digit| digit as u8))
        .collect::<Option<_>>()?;
    (!digits.is_empty()).then(|| {
        digits
            .chunks(2)
            .map(|pair| pair.iter().fold(0, |all, own| all << 4 | own))
            .collect()
    })
}

#[cfg(test)]
mod tests;
