//! What Git is about to do, as far as anybody can tell from outside.
//!
//! **Proven** is the server, and what a commit says: its text has the checksum that gets signed. **Only said** is everything about a
//! push, because Git signs in before it says what it sends. A program that has a yes can send something else.

use aws_lc_rs::digest;
use std::fs::File;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// No commit is that long, except on purpose.
const LONGEST: u64 = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Work {
    /// `git push`, before it has begun.
    Push(Push),
    /// `git fetch`, `git pull`, `git clone`, `git ls-remote`.
    Get { repository: String },
    /// Another command on a server.
    Command(String),
    /// Somebody wants to work on the server.
    Shell,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Push {
    /// On the server, `sam/shop`.
    pub repository: String,
    /// Branches and tags there.
    pub to: Vec<String>,
    /// How many commits aren't on any branch that this computer has seen on the server.
    pub commits: Option<u32>,
    /// It replaces what is there, or takes it away.
    pub is_forced: bool,
}

/// Options of `ssh` with a value.
const WITH_VALUE: &str = "BbcDEeFIiJLlmOoPpQRSWw";

/// The server as `ssh` was told, and what it is to do there.
pub fn ssh(words: &[String]) -> Option<(String, Vec<String>)> {
    let mut rest = words.iter().skip(1).peekable();
    let (mut host, mut port) = (None, None);
    // There can be options after the server, too.
    while let Some(word) = rest.next_if(|word| host.is_none() || word.starts_with('-')) {
        let Some(letters) = word.strip_prefix('-').filter(|letters| !letters.is_empty()) else {
            host = Some(word.as_str());
            continue;
        };
        if letters == "-" {
            host = host.or_else(|| rest.next().map(String::as_str));
            break;
        }
        let Some(at) = letters.find(|letter| WITH_VALUE.contains(letter)) else {
            continue;
        };
        let value = match &letters[at + 1..] {
            "" => rest.next()?.as_str(),
            value => value,
        };
        if letters[at..].starts_with('p') {
            port = Some(value.to_owned());
        }
    }
    let host = host?;
    let host = host.strip_prefix("ssh://").unwrap_or(host);
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    let host = match port.filter(|port| port != "22") {
        Some(port) => format!("[{host}]:{port}"),
        None => host.to_owned(),
    };
    Some((host, rest.cloned().collect()))
}

/// `git` is the program that has started `ssh`, with the folder it works in.
pub fn work(ssh: &[String], git: Option<(&[String], &Path)>) -> Work {
    let whole = ssh.join(" ");
    let Some((command, repository)) = whole.split_once(' ') else {
        return if whole.is_empty() {
            Work::Shell
        } else {
            Work::Command(whole)
        };
    };
    let repository = repository
        .trim_matches('\'')
        .trim_start_matches('/')
        .trim_end_matches(".git")
        .to_owned();
    match command {
        "git-upload-pack" => Work::Get { repository },
        "git-receive-pack" => {
            let push = git
                .and_then(|(words, folder)| push(words, folder))
                .unwrap_or_default();
            Work::Push(Push { repository, ..push })
        }
        _ => Work::Command(whole),
    }
}

fn push(words: &[String], folder: &Path) -> Option<Push> {
    let mut folder = folder.to_owned();
    let mut words = words.iter().skip(1);
    // Before the word `push`: where, and settings.
    loop {
        match words.next()?.as_str() {
            "-C" => folder.push(words.next()?),
            "-c" | "--exec-path" | "--namespace" => drop(words.next()?),
            "push" => break,
            word if word.starts_with('-') => {}
            _ => return None,
        }
    }
    let mut push = Push::default();
    let (mut names, mut takes_away, mut everything) = (Vec::new(), false, false);
    while let Some(word) = words.next() {
        match word.as_str() {
            "-f" | "--force" | "--mirror" => push.is_forced = true,
            word if word.starts_with("--force-") => push.is_forced = true,
            "-d" | "--delete" => takes_away = true,
            "--all" | "--branches" | "--tags" => everything = true,
            "-o" | "--push-option" | "--receive-pack" | "--exec" | "--repo" => drop(words.next()),
            word if word.starts_with('-') => {}
            word => names.push(word),
        }
    }
    let here = || said(&folder, &["symbolic-ref", "--short", "HEAD"]);
    let mut from = Vec::new();
    for name in names.iter().skip(1) {
        push.is_forced |= name.starts_with('+') || name.starts_with(':') || takes_away;
        let name = name.trim_start_matches('+');
        let (local, remote) = name.split_once(':').unwrap_or((name, name));
        let remote = remote.strip_prefix("refs/heads/").unwrap_or(remote);
        let remote = if remote == "HEAD" {
            here()?
        } else {
            remote.to_owned()
        };
        push.to.push(remote);
        from.extend((!local.is_empty() && !takes_away).then(|| local.to_owned()));
    }
    if push.to.is_empty() && !everything {
        push.to.extend(here());
        from.push("HEAD".into());
    }
    if !from.is_empty() && from.iter().all(|name| !name.starts_with('-')) {
        let mut ask = vec!["rev-list", "--count"];
        ask.extend(from.iter().map(String::as_str));
        ask.extend(["--not", "--remotes", "--"]);
        push.commits = said(&folder, &ask).and_then(|count| count.parse().ok());
    }
    Some(push)
}

/// Asks Git about a folder that may belong to anybody. These two questions start no other program, and the settings make sure of it.
fn said(folder: &Path, ask: &[&str]) -> Option<String> {
    let mut git = Command::new("git");
    git.args([
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.hooksPath=/dev/null",
        "-C",
    ])
    .arg(folder)
    .args(ask);
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_CONFIG_PARAMETERS",
        "GIT_CONFIG_COUNT",
        "GIT_EXTERNAL_DIFF",
    ] {
        git.env_remove(name);
    }
    let output = git
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// What a signature of Git is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signed {
    /// `commit`, `tag` or `push`.
    pub what: &'static str,
    /// The first line of its message, or the tag's name.
    pub title: String,
    pub author: String,
}

/// Finds the commit behind a checksum. `ssh-keygen` gets it as a file, and nobody has to believe that: what is in there has this
/// checksum, or it is something else.
pub fn signed(ssh_keygen: &[String], folder: &Path, hash: &str, sum: &[u8]) -> Option<Signed> {
    let hash = match hash {
        "sha512" => &digest::SHA512,
        "sha256" => &digest::SHA256,
        _ => return None,
    };
    let file: PathBuf = folder.join(ssh_keygen.last()?);
    // A pipe with a name would let Doma wait for ever.
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(file)
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut text = Vec::new();
    file.take(LONGEST).read_to_end(&mut text).ok()?;
    if digest::digest(hash, &text).as_ref() != sum {
        return None;
    }
    let text = String::from_utf8_lossy(&text);
    let (head, message) = text.split_once("\n\n")?;
    let field = |name: &str| {
        head.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(' '))
    };
    let person = |line: &str| {
        line.split_once(" <")
            .map_or(line, |(name, _)| name)
            .to_owned()
    };
    let first = message.lines().next().unwrap_or_default().to_owned();
    if field("tree").is_some() {
        Some(Signed {
            what: "commit",
            title: first,
            author: person(field("author")?),
        })
    } else if let Some(pusher) = field("pusher") {
        Some(Signed {
            what: "push",
            title: first,
            author: person(pusher),
        })
    } else {
        Some(Signed {
            what: "tag",
            title: field("tag")?.into(),
            author: person(field("tagger")?),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_of_ssh_say_where_and_what() {
        let read = |words: &str| {
            let words: Vec<String> = words.split(' ').map(str::to_owned).collect();
            ssh(&words).map(|(host, command)| (host, work(&command, None)))
        };
        let get = Work::Get {
            repository: "sam/shop".into(),
        };
        let github = Some(("github.com".into(), get));
        assert_eq!(
            read("ssh -o SendEnv=GIT_PROTOCOL git@github.com git-upload-pack 'sam/shop.git'"),
            github
        );
        assert_eq!(
            read("ssh -oA=b -vT -p22 git@github.com git-upload-pack '/sam/shop.git'"),
            github
        );
        assert_eq!(
            read("ssh -p 2222 sam@10.0.0.4"),
            Some(("[10.0.0.4]:2222".into(), Work::Shell))
        );
        assert_eq!(
            read("ssh server -v -p 7 uptime"),
            Some(("[server]:7".into(), Work::Command("uptime".into())))
        );
        assert_eq!(
            read("ssh -v -- server ls -l"),
            Some(("server".into(), Work::Command("ls -l".into())))
        );
        assert_eq!(read("ssh"), None);
        assert_eq!(read("ssh -p"), None);
    }
}
