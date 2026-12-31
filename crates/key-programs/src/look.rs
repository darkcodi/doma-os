//! What a program of the owner is about to do: where `ssh` goes, which commits `git` pushes, and what `ssh-keygen` signs. The program
//! `doma-key-look` finds that out as the owner, whose files the service can't read, and prints it as JSON.
//!
//! **Nobody may take it for proof.** Every program of the owner can write into `known_hosts` and into the settings of a project. The service
//! compares what counts: the key of a server with those that are here, and the text of a commit with its checksum.

use crate::git::{self, Push, Told, Work};
use crate::keys::{checksum, public_of};
use base64::{Engine, engine::general_purpose::STANDARD};
use doma_who::{Chain, Program, Reader};
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::fs::File;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Mutex, PoisonError};

/// No commit is that long, except on purpose. All of it together may have 64 KB.
const LONGEST_TEXT: u64 = 40 * 1024;
/// So many addresses of a project are looked at.
const ADDRESSES: usize = 4;
/// Of each server.
const KEYS: usize = 16;

/// A server by the name that the owner's settings have for it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Place {
    /// `github.com`, `[10.0.0.4]:2222`
    pub host: String,
    /// The account there.
    pub user: String,
    /// The checksums of the keys that `known_hosts` has for this name.
    pub keys: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Look {
    /// Where the words of `ssh` lead.
    pub told: Option<Place>,
    /// Where the address of the project leads, for `git` around it. Several if nobody can say which one is meant.
    pub meant: Vec<Place>,
    pub push: Option<Push>,
    /// What gets signed, in Base64.
    pub text: String,
}

impl Look {
    /// Nothing, if it can't be read.
    pub fn read(json: &str) -> Look {
        serde_json::from_str(json).unwrap_or_default()
    }

    pub fn text(&self) -> Vec<u8> {
        STANDARD.decode(&self.text).unwrap_or_default()
    }
}

/// Fills in one thing after the other, the quick ones first, because somebody waits. Whoever has no more time takes what is there.
pub fn look(pid: i32, found: &Mutex<Look>) -> Option<()> {
    let chain = Reader::default().of_pid(pid)?;
    let note = |change: &dyn Fn(&mut Look)| {
        change(&mut found.lock().unwrap_or_else(PoisonError::into_inner));
    };
    let first = chain.first();
    let gits = around(&chain);
    match first.name.as_str() {
        "ssh" => {
            let told = git::ssh(&first.words)?;
            let place = told_by(first, &told);
            note(&|look| look.told = Some(place.clone()));
            let (git, above) = gits.split_first()?;
            let mut meant = git.leads(&told.work);
            // `git pull` starts `git fetch`, and a hook of `git commit` can turn into `git push`. Only the first of them leads there by itself.
            for git in above {
                let theirs = git.leads(&told.work);
                meant.retain(|place| theirs.contains(place));
            }
            note(&|look| look.meant.clone_from(&meant));
            if let Work::Push(_) = told.work {
                let push = git.push();
                note(&|look| look.push.clone_from(&push));
            }
        }
        "ssh-keygen" => {
            let text = signs(first)?;
            note(&|look| look.text = STANDARD.encode(&text));
            // Whoever may push there with this key may sign for it, too.
            let meant = gits.first()?.pushes_to(None);
            note(&|look| look.meant.clone_from(&meant));
        }
        _ => {}
    }
    Some(())
}

/// The `git` that has started it, and each `git` around that one.
fn around(chain: &Chain) -> Vec<Git<'_>> {
    let above = chain.programs.iter().skip(1);
    let gits = above.take_while(|program| program.name == "git");
    let gits = gits.map(|git| Git {
        words: &git.words,
        folder: git.folder.as_deref().unwrap_or(Path::new("/")),
        environment: environment(git.pid),
    });
    gits.collect()
}

fn told_by(ssh: &Program, told: &Told) -> Place {
    let folder = ssh.folder.as_deref().unwrap_or(Path::new("/"));
    place(&ssh.words[1..told.until], folder).unwrap_or_else(|| Place {
        host: told.host.clone(),
        ..Place::default()
    })
}

/// Asks `ssh` itself where these words lead, because the owner's settings can have other names for a server.
fn place(words: &[String], folder: &Path) -> Option<Place> {
    let mut ssh = Command::new("ssh");
    ssh.arg("-G").args(words).current_dir(folder);
    let said = said(&mut ssh)?;
    let get = |name: &str| {
        let mut lines = said.lines();
        let line = lines.find_map(|line| line.strip_prefix(name)?.strip_prefix(' '));
        line.filter(|value| *value != "none").unwrap_or_default()
    };
    let (host, port) = (get("hostname"), get("port"));
    // As OpenSSH looks for it in `known_hosts`.
    let host = match (get("hostkeyalias"), port) {
        ("", "" | "22") => host.to_owned(),
        ("", port) => format!("[{host}]:{port}"),
        (alias, _) => alias.to_owned(),
    };
    let host = host.to_ascii_lowercase();
    if host.is_empty() || host.starts_with('-') {
        return None;
    }
    let files = [get("userknownhostsfile"), get("globalknownhostsfile")];
    let files = files.iter().flat_map(|files| files.split_whitespace());
    let files = files.filter(|file| *file != "/dev/null" && Path::new(file).is_file());
    let mut keys = Vec::new();
    for file in files {
        // It also knows names that are kept as checksums.
        let mut find = Command::new("ssh-keygen");
        find.args(["-F", &host, "-f", file]);
        let lines = said_or_nothing(&mut find);
        // Marks such as `@revoked` are in front of a name.
        let lines = lines.lines().filter(|line| !line.starts_with(['#', '@']));
        let lines = lines.filter_map(|line| line.split_once(' '));
        keys.extend(lines.filter_map(|(_, key)| Some(checksum(&public_of(key)?))));
    }
    keys.truncate(KEYS);
    let user = get("user").to_owned();
    Some(Place { host, user, keys })
}

/// The text that `ssh-keygen -Y sign` gets as a file from Git.
fn signs(keygen: &Program) -> Option<Vec<u8>> {
    let is_signing = keygen
        .words
        .windows(2)
        .any(|words| words[0] == "-Y" && words[1] == "sign");
    let file = keygen.words.last().filter(|_| is_signing)?;
    let file = keygen.folder.as_deref()?.join(file);
    // A pipe with a name would let this wait for ever.
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(file)
        .ok()?;
    let size = file.metadata().ok().filter(std::fs::Metadata::is_file)?;
    let mut text = Vec::new();
    // A part of it would have another checksum.
    (size.len() <= LONGEST_TEXT).then_some(())?;
    file.take(LONGEST_TEXT).read_to_end(&mut text).ok()?;
    Some(text)
}

/// Asks Git about a folder that may belong to anybody.
struct Git<'a> {
    words: &'a [String],
    folder: &'a Path,
    environment: Vec<(String, String)>,
}

impl Git<'_> {
    /// **No question here starts another program,** and the settings make sure of it.
    fn said(&self, ask: &[&str]) -> Option<String> {
        let mut git = Command::new("git");
        for setting in [
            "core.fsmonitor=false",
            "core.hooksPath=/dev/null",
            "core.pager=cat",
        ] {
            git.args(["-c", setting]);
        }
        // Git is in its folder already, so `-C` has been done.
        let place = git::called(self.words).map(|called| called.place);
        let mut place = place.unwrap_or_default().into_iter();
        while let Some(word) = place.next() {
            match word {
                "-C" => drop(place.next()),
                word => drop(git.arg(word)),
            }
        }
        git.args(ask)
            .current_dir(self.folder)
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("LC_ALL", "C");
        let own = ["GIT_DIR", "GIT_WORK_TREE"];
        for (name, value) in &self.environment {
            if own.contains(&name.as_str()) {
                git.env(name, value);
            }
        }
        said(&mut git).map(|said| said.trim().to_owned())
    }

    /// Its command and what follows, also behind a name that the owner has given it, such as `git p`.
    fn called(&self) -> Option<(String, Vec<String>)> {
        const KNOWN: [&str; 6] = ["push", "fetch", "pull", "clone", "ls-remote", "commit"];
        // With one of these, the shell does something else, too.
        const SIGNS: [char; 10] = [';', '&', '|', '$', '`', '(', '<', '>', '#', '\n'];
        let called = git::called(self.words)?;
        let (what, rest) = (called.what.to_owned(), called.rest.to_vec());
        if KNOWN.contains(&called.what) {
            return Some((what, rest));
        }
        let alias = self.said(&["config", "--get", &format!("alias.{what}")]);
        let alias = alias.and_then(|alias| match alias.strip_prefix('!') {
            None => Some(alias),
            // `!git push` is the same as `push`.
            Some(line) if line.contains(SIGNS) => None,
            Some(line) => Some(line.trim_start().strip_prefix("git ")?.to_owned()),
        });
        let Some(alias) = alias else {
            return Some((what, rest));
        };
        let mut words = alias.split_whitespace().map(str::to_owned);
        Some((words.next()?, words.chain(rest).collect()))
    }

    fn branch(&self) -> Option<String> {
        self.said(&["symbolic-ref", "--short", "HEAD"])
    }

    /// The addresses that belong to this name of a remote, or this address in place of one.
    fn addresses(&self, remote: &str, pushes: bool) -> Vec<String> {
        let mut ask = vec!["remote", "get-url", "--all"];
        ask.extend(pushes.then_some("--push"));
        ask.extend(["--", remote]);
        let said = self.said(&ask);
        // `url.….insteadOf` counts for an address, too.
        let said = said.or_else(|| self.said(&["ls-remote", "--get-url", "--", remote]));
        let said = said.unwrap_or_else(|| remote.to_owned());
        said.lines().map(str::to_owned).collect()
    }

    /// The remote of the branch that is checked out, or the only one.
    fn usual(&self, pushes: bool) -> Option<String> {
        let form = match pushes {
            true => "--format=%(push:remotename)",
            false => "--format=%(upstream:remotename)",
        };
        let of_the_branch = self.branch().and_then(|branch| {
            let branch = format!("refs/heads/{branch}");
            self.said(&["for-each-ref", form, &branch])
        });
        let of_the_branch = of_the_branch.filter(|remote| !remote.is_empty());
        of_the_branch.or_else(|| {
            let all = self.said(&["remote"])?;
            let mut all = all.lines();
            let first = all.next()?;
            let is_origin = |remote: &&str| *remote == "origin";
            match all.clone().next() {
                None => Some(first.to_owned()),
                Some(_) => std::iter::once(first)
                    .chain(all)
                    .find(is_origin)
                    .map(Into::into),
            }
        })
    }

    /// Where this command leads, if this is what it does at a server. **Most commands lead nowhere:** `git commit` needs no server, so what
    /// wants one below it is something else.
    fn leads(&self, work: &Work) -> Vec<Place> {
        let Some((what, rest)) = self.called() else {
            return Vec::new();
        };
        match (work, what.as_str()) {
            (Work::Push(_), "push") => self.pushes_to(git::pushes(&rest).remote),
            (Work::Get(_), "fetch" | "pull" | "clone" | "ls-remote") => {
                let named = git::fetches(&rest).map(str::to_owned);
                self.to(named, false)
            }
            // `git remote update` goes to each address of the project.
            (Work::Get(_), "remote" | "archive") => {
                let all = self.said(&["remote", "-v"]).unwrap_or_default();
                let all = all
                    .lines()
                    .filter_map(|line| Some(line.split_once('\t')?.1.rsplit_once(' ')?.0));
                let mut all: Vec<String> = all.map(str::to_owned).collect();
                all.sort();
                all.dedup();
                self.places(all)
            }
            _ => Vec::new(),
        }
    }

    /// Where the commits of this project go.
    fn pushes_to(&self, remote: Option<String>) -> Vec<Place> {
        self.to(remote, true)
    }

    /// This remote, or the usual one.
    fn to(&self, remote: Option<String>, pushes: bool) -> Vec<Place> {
        self.places(match remote.or_else(|| self.usual(pushes)) {
            Some(remote) => self.addresses(&remote, pushes),
            None => Vec::new(),
        })
    }

    fn places(&self, addresses: Vec<String>) -> Vec<Place> {
        let options = self.options_of_ssh();
        let found = addresses.iter().filter_map(|text| {
            let words = [options.clone(), git::address(text)?].concat();
            place(&words, self.folder)
        });
        found.take(ADDRESSES).collect()
    }

    /// `core.sshCommand` can name other settings for `ssh`. They come from the project, and not from the `ssh` that runs: a hook could have
    /// started that one with a server of its own.
    fn options_of_ssh(&self) -> Vec<String> {
        let own = |(name, value): &(String, String)| {
            (name == "GIT_SSH_COMMAND" && !value.is_empty()).then(|| value.clone())
        };
        let own = self.environment.iter().find_map(own);
        let command = own.or_else(|| self.said(&["config", "--get", "core.sshCommand"]));
        let words = words_of(&command.unwrap_or_default());
        let mut words = words.into_iter();
        let program = words.next().unwrap_or_default();
        match Path::new(&program).file_name() == Some(OsStr::new("ssh")) {
            true => words.collect(),
            false => Vec::new(),
        }
    }

    fn push(&self) -> Option<Push> {
        let (what, rest) = self.called()?;
        (what == "push").then_some(())?;
        let pushes = git::pushes(&rest);
        let here = |name: &str| match name {
            "HEAD" | "@" => self.branch(),
            name => Some(name.to_owned()),
        };
        let mut from = Vec::new();
        let mut push = Push {
            is_forced: pushes.is_forced,
            ..Push::default()
        };
        for (own, there) in &pushes.what {
            push.to.extend(here(there));
            from.extend((!own.is_empty()).then(|| own.clone()));
        }
        if pushes.what.is_empty() && !pushes.everything {
            push.to.extend(self.branch());
            from.push("HEAD".into());
        }
        if !from.is_empty() && from.iter().all(|name| !name.starts_with('-')) {
            let mut ask = vec!["rev-list", "--count"];
            ask.extend(from.iter().map(String::as_str));
            ask.extend(["--not", "--remotes", "--"]);
            push.commits = self.said(&ask).and_then(|count| count.parse().ok());
        }
        Some(push)
    }
}

/// As a shell takes a line apart, for the usual ways to write one.
fn words_of(line: &str) -> Vec<String> {
    let (mut words, mut word, mut quote) = (Vec::new(), None::<String>, None);
    let mut letters = line.chars();
    while let Some(letter) = letters.next() {
        match (letter, quote) {
            (letter, Some(own)) if letter == own => quote = None,
            ('\'' | '"', None) => {
                quote = Some(letter);
                word.get_or_insert_default();
            }
            ('\\', None | Some('"')) => word.get_or_insert_default().extend(letters.next()),
            (letter, None) if letter.is_whitespace() => words.extend(word.take()),
            (letter, _) => word.get_or_insert_default().push(letter),
        }
    }
    words.extend(word);
    words
}

fn environment(pid: i32) -> Vec<(String, String)> {
    let bytes = std::fs::read(format!("/proc/{pid}/environ")).unwrap_or_default();
    let lines = bytes.split(|byte| *byte == 0);
    let lines = lines.filter_map(|line| {
        let line = String::from_utf8_lossy(line);
        let (name, value) = line.split_once('=')?;
        name.starts_with("GIT_")
            .then(|| (name.into(), value.into()))
    });
    lines.collect()
}

fn said(command: &mut Command) -> Option<String> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // SAFETY: between the fork and the start of the program, this only calls the kernel.
    unsafe {
        command.pre_exec(|| {
            // Counting commits can take long. It ends with whoever has asked.
            let kill = Some(rustix::process::Signal::KILL);
            rustix::process::set_parent_process_death_signal(kill)?;
            Ok(())
        });
    }
    let output = command.output().ok()?;
    let is_good = output.status.success();
    is_good.then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// `ssh-keygen -F` fails if the name isn't there.
fn said_or_nothing(command: &mut Command) -> String {
    said(command).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_taken_apart_as_a_shell_does_it() {
        assert_eq!(
            words_of(r#"/x/ssh -F "a b" -o 'C=\d' e\ f ''"#),
            ["/x/ssh", "-F", "a b", "-o", r"C=\d", "e f", ""]
        );
        assert!(words_of("  ").is_empty());
    }

    #[test]
    fn nonsense_says_nothing() {
        for nonsense in ["", "[]", "{", r#"{"told":7}"#] {
            assert_eq!(Look::read(nonsense), Look::default());
        }
        // From a newer one.
        let look = Look::read(r#"{"told":{"host":"a","new":1},"more":[]}"#);
        assert_eq!(look.told.unwrap().host, "a");
    }
}
