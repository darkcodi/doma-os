//! What Git and `ssh` are about to do, from their words.
//!
//! **Certain** is the server, and what a commit says: its text has the checksum that gets signed. What the server is asked to do stands in the
//! words of `ssh`, which the kernel keeps. **Only said** is everything about a push, because Git signs in before it says what it sends. A
//! program that has a yes can send something else.

use aws_lc_rs::digest;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Work {
    /// `git push`, before it has begun. The text is the repository on the server, `sam/shop`.
    Push(String),
    /// `git fetch`, `git pull`, `git clone`, `git ls-remote`.
    Get(String),
    /// Another command on a server.
    Command(String),
    /// Somebody wants to work on the server.
    Shell,
}

/// What a push is about, as Git says it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Push {
    /// Branches and tags on the server.
    pub to: Vec<String>,
    /// How many commits aren't on any branch that this computer has seen on the server.
    pub commits: Option<u32>,
    /// It replaces what is there, or takes it away.
    pub is_forced: bool,
}

/// Where the words of `ssh` lead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Told {
    /// `github.com`, `10.0.0.4`, or a name from the owner's settings.
    pub host: String,
    pub work: Work,
    /// So many words come before the ones for the server, with `ssh` itself.
    pub until: usize,
}

/// Options of `ssh` with a value.
const WITH_VALUE: &str = "BbcDEeFIiJLlmOoPpQRSWw";

/// Reads the words of `ssh` as it does itself. `None` if they lead nowhere.
pub fn ssh(words: &[String]) -> Option<Told> {
    let (mut at, mut host) = (1, None);
    // There can be options after the server, too.
    while let Some(word) = words.get(at) {
        let Some(letters) = word.strip_prefix('-').filter(|letters| !letters.is_empty()) else {
            if host.is_some() {
                break;
            }
            host = Some(word);
            at += 1;
            continue;
        };
        at += 1;
        if letters == "-" {
            if host.is_none() {
                host = words.get(at);
                at += 1;
            }
            break;
        }
        if let Some(option) = letters.find(|letter| WITH_VALUE.contains(letter))
            && letters[option + 1..].is_empty()
        {
            at += 1;
        }
    }
    let host = host?;
    let host = host.strip_prefix("ssh://").unwrap_or(host);
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    let until = at.min(words.len());
    Some(Told {
        host: host.to_owned(),
        work: work(&words[until..].join(" ")),
        until,
    })
}

/// What the server is to do. **Only exactly what Git sends counts as Git's,** because the shell over there runs all of it:
/// `git-upload-pack 'x'; rm -rf .` is something else.
fn work(command: &str) -> Work {
    if command.is_empty() {
        return Work::Shell;
    }
    let gits = || {
        let (program, repository) = command.split_once(' ')?;
        let repository = unquoted(repository)?;
        let repository = repository.strip_prefix('/').unwrap_or(&repository);
        let repository = repository.strip_suffix(".git").unwrap_or(repository);
        match program {
            "git-receive-pack" => Some(Work::Push(repository.into())),
            "git-upload-pack" | "git-upload-archive" => Some(Work::Get(repository.into())),
            _ => None,
        }
    };
    gits().unwrap_or_else(|| Work::Command(command.into()))
}

/// Git's way to write a text for a shell: between two `'`, and `'` and `!` as `'\''` and `'\!'`. `None` for everything else.
fn unquoted(text: &str) -> Option<String> {
    let mut plain = String::new();
    let mut rest = text.strip_prefix('\'')?;
    loop {
        let (inside, after) = rest.split_once('\'')?;
        plain.push_str(inside);
        if after.is_empty() {
            return Some(plain);
        }
        let after = after.strip_prefix('\\')?;
        let sign = after
            .chars()
            .next()
            .filter(|sign| ['\'', '!'].contains(sign))?;
        plain.push(sign);
        rest = after[1..].strip_prefix('\'')?;
    }
}

/// The words of `git` after its own options: `push`, `origin`, `main`.
pub struct Called<'a> {
    /// What stands behind `-C`, one inside the other, and `--git-dir`, `--work-tree`.
    pub place: Vec<&'a str>,
    pub what: &'a str,
    pub rest: &'a [String],
}

pub fn called(words: &[String]) -> Option<Called<'_>> {
    let mut place = Vec::new();
    let mut at = 1;
    loop {
        let word = words.get(at)?.as_str();
        at += 1;
        match word {
            "-C" | "--git-dir" | "--work-tree" => {
                place.extend([word, words.get(at)?.as_str()]);
                at += 1;
            }
            "-c" | "--exec-path" | "--namespace" | "--super-prefix" | "--config-env" => at += 1,
            word if word.starts_with("--git-dir=") || word.starts_with("--work-tree=") => {
                place.push(word)
            }
            word if word.starts_with('-') => {}
            what => {
                return Some(Called {
                    place,
                    what,
                    rest: &words[at..],
                });
            }
        }
    }
}

/// `git push origin main`, taken apart.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pushes {
    /// Where to, if somebody says it: the name of a remote or an address.
    pub remote: Option<String>,
    /// What from here, and what it is called there.
    pub what: Vec<(String, String)>,
    pub is_forced: bool,
    pub everything: bool,
}

pub fn pushes(rest: &[String]) -> Pushes {
    let mut push = Pushes::default();
    let (mut names, mut takes_away) = (Vec::new(), false);
    let mut words = rest.iter();
    while let Some(word) = words.next() {
        // Git also takes the beginning of a long name, if there is only one that fits.
        let is = |name: &str, least: usize| word.len() >= least && name.starts_with(word.as_str());
        if !word.starts_with('-') {
            names.push(word.as_str());
        } else if word == "--force" || word.starts_with("--force-") {
            push.is_forced = true;
        } else if is("--mirror", 3) {
            (push.is_forced, push.everything) = (true, true);
        } else if is("--prune", 5) {
            push.is_forced = true;
        } else if is("--delete", 4) {
            (push.is_forced, takes_away) = (true, true);
        } else if is("--all", 4) || is("--branches", 3) || is("--tags", 4) {
            push.everything = true;
        } else if is("--push-option", 5) || is("--receive-pack", 5) || is("--exec", 3) {
            words.next();
        } else if is("--repo", 5) {
            push.remote = words.next().cloned();
        } else if let Some(remote) = word.strip_prefix("--repo=") {
            push.remote = Some(remote.into());
        } else if !word.starts_with("--") {
            // Several short ones can stand together: `-fu`.
            for (at, letter) in word.char_indices().skip(1) {
                match letter {
                    'f' => push.is_forced = true,
                    'd' => (push.is_forced, takes_away) = (true, true),
                    // The rest of it is its value, or the next word.
                    'o' => {
                        if at + 1 == word.len() {
                            words.next();
                        }
                        break;
                    }
                    _ => {}
                }
            }
        }
    }
    let mut names = names.into_iter();
    push.remote = names.next().map(str::to_owned).or(push.remote);
    for name in names {
        push.is_forced |= name.starts_with('+') || name.starts_with(':');
        let name = name.trim_start_matches('+');
        let (from, to) = name.split_once(':').unwrap_or((name, name));
        let from = if takes_away { "" } else { from };
        let to = to.strip_prefix("refs/heads/").unwrap_or(to);
        push.what.push((from.into(), to.into()));
    }
    push
}

/// Where `git fetch`, `pull`, `clone` and `ls-remote` go, if somebody says it.
pub fn fetches(rest: &[String]) -> Option<&str> {
    let with_value = [
        "-b",
        "--branch",
        "-o",
        "--origin",
        "--upload-pack",
        "-u",
        "--depth",
        "--deepen",
        "--shallow-since",
        "--shallow-exclude",
        "-j",
        "--jobs",
        "--reference",
        "-c",
        "--config",
        "--template",
        "--separate-git-dir",
        "--filter",
        "--refmap",
        "-s",
        "--strategy",
        "-X",
        "--strategy-option",
        "--server-option",
    ];
    let mut words = rest.iter().map(String::as_str);
    while let Some(word) = words.next() {
        match word {
            "--" => return words.next(),
            word if with_value.contains(&word) => drop(words.next()),
            word if word.starts_with('-') => {}
            word => return Some(word),
        }
    }
    None
}

/// The user, the server and its port in an address of Git, for `ssh -G`. `None` if it doesn't lead over SSH.
pub fn address(text: &str) -> Option<Vec<String>> {
    let (at, port) = if let Some(rest) = ["ssh://", "git+ssh://", "ssh+git://"]
        .iter()
        .find_map(|start| text.strip_prefix(start))
    {
        let at = rest.split('/').next()?;
        // `[::1]:22`
        let (user, host) = at.rsplit_once('@').unwrap_or(("", at));
        let (host, port) = match host.strip_prefix('[').and_then(|host| host.split_once(']')) {
            Some((host, rest)) => (host, rest.strip_prefix(':')),
            None => match host.split_once(':') {
                Some((host, port)) => (host, Some(port)),
                None => (host, None),
            },
        };
        let user = user.split(':').next().unwrap_or(user);
        let at = match user {
            "" => host.to_owned(),
            user => format!("{user}@{host}"),
        };
        (at, port.filter(|port| !port.is_empty()))
    } else {
        // `git@github.com:sam/shop.git`. A path of this computer can have a colon, but only behind a slash.
        let (at, _) = text.split_once(':')?;
        if text.contains("://") || at.contains('/') {
            return None;
        }
        (at.to_owned(), None)
    };
    let is_odd = at.is_empty() || at.starts_with('-') || at.ends_with('@');
    let port = port.map(|port| ["-p".to_owned(), port.to_owned()]);
    let port_is_odd = port
        .as_ref()
        .is_some_and(|[_, port]| port.parse::<u16>().is_err());
    if is_odd || port_is_odd {
        return None;
    }
    Some(port.into_iter().flatten().chain([at]).collect())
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

/// What this text of Git says, if it has this checksum. Nobody has to believe whoever has brought it.
pub fn signed(text: &[u8], hash: &str, sum: &[u8]) -> Option<Signed> {
    let hash = match hash {
        "sha512" => &digest::SHA512,
        "sha256" => &digest::SHA256,
        _ => return None,
    };
    if digest::digest(hash, text).as_ref() != sum {
        return None;
    }
    let text = String::from_utf8_lossy(text);
    let (head, message) = text.split_once("\n\n")?;
    let field = |name: &str| {
        let mut lines = head.lines();
        lines.find_map(|line| line.strip_prefix(name)?.strip_prefix(' '))
    };
    let person = |line: &str| {
        let name = line.split_once(" <").map_or(line, |(name, _)| name);
        name.to_owned()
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

    fn words(line: &str) -> Vec<String> {
        line.split(' ').map(str::to_owned).collect()
    }

    fn read(line: &str) -> Option<(String, Work)> {
        ssh(&words(line)).map(|told| (told.host, told.work))
    }

    #[test]
    fn the_words_of_ssh_say_where_and_what() {
        let github = Some(("github.com".to_owned(), Work::Get("sam/shop".into())));
        for line in [
            "ssh -o SendEnv=GIT_PROTOCOL git@github.com git-upload-pack 'sam/shop.git'",
            "ssh -oA=b -vT -p22 git@github.com git-upload-pack '/sam/shop.git'",
            "ssh ssh://git@github.com git-upload-pack 'sam/shop'",
        ] {
            assert_eq!(read(line), github, "{line}");
        }
        let at = |host: &str, work| Some((host.to_owned(), work));
        let command = |text: &str| Work::Command(text.into());
        assert_eq!(
            read("ssh -p 2222 sam@10.0.0.4"),
            at("10.0.0.4", Work::Shell)
        );
        assert_eq!(
            read("ssh server -v -p 7 uptime"),
            at("server", command("uptime"))
        );
        assert_eq!(
            read("ssh -v -- server ls -l"),
            at("server", command("ls -l"))
        );
        assert_eq!(read("ssh"), None);
        assert_eq!(read("ssh -p"), None);
        let told = ssh(&words("ssh -F x -p 7 sam@server -v git-receive-pack 'a'")).unwrap();
        assert_eq!((told.until, told.work), (7, Work::Push("a".into())));
    }

    /// The shell on the server runs the whole line.
    #[test]
    fn only_what_git_sends_is_gits() {
        for line in [
            "git-upload-pack 'x'; rm -rf .",
            "git-upload-pack 'x' ; 'y'",
            "git-upload-pack x",
            "git-upload-pack 'x",
            "git-upload-pack 'a'$(reboot)'b'",
            r"git-upload-pack 'a'\;reboot'b'",
            "git-receive-pack 'x' …",
            "git-lfs-authenticate sam/shop upload",
        ] {
            assert_eq!(work(line), Work::Command(line.into()));
        }
        assert_eq!(
            work(r"git-receive-pack 'it'\''s here'\!'.git'"),
            Work::Push("it's here!".into())
        );
    }

    #[test]
    fn a_push_says_what_goes_where() {
        let read = |line: &str| {
            let words = words(line);
            let called = called(&words).unwrap();
            assert_eq!(called.what, "push");
            pushes(called.rest)
        };
        let what = |from: &str, to: &str| (from.to_owned(), to.to_owned());
        let push = read("git -C shop -c a=b push -u origin main:refs/heads/next v1");
        assert_eq!(push.remote.as_deref(), Some("origin"));
        assert_eq!(push.what, [what("main", "next"), what("v1", "v1")]);
        assert!(!push.is_forced && !push.everything);
        assert_eq!(read("git push"), Pushes::default());
        for forced in [
            "-f o a",
            "-fu o a",
            "-qf o a",
            "o +a",
            "--force-with-lease o a",
            "--mirror o",
            "--mirr o",
            "--prune o",
        ] {
            assert!(read(&format!("git push {forced}")).is_forced, "{forced}");
        }
        for other in ["-u o a", "-o f o a", "-of o a", "-4q o a"] {
            let push = read(&format!("git push {other}"));
            assert!(!push.is_forced, "{other}");
            assert_eq!(push.what, [what("a", "a")], "{other}");
        }
        assert_eq!(read("git push --repo=o").remote.as_deref(), Some("o"));
        for gone in ["o :old", "-d o old", "-qd o old", "--del o old"] {
            let push = read(&format!("git push {gone}"));
            assert!(push.is_forced);
            assert_eq!(push.what, [what("", "old")], "{gone}");
        }
        assert!(read("git push --all").everything);
        assert!(called(&words("git --version")).is_none());
        assert_eq!(
            called(&words("git -C a --git-dir=b status")).unwrap().place,
            ["-C", "a", "--git-dir=b"]
        );
        assert_eq!(fetches(&words("--depth 1 -b x up stable")), Some("up"));
        assert_eq!(fetches(&words("--all")), None);
    }

    #[test]
    fn an_address_leads_over_ssh_or_not() {
        let read = |text: &str| address(text).map(|words| words.join(" "));
        assert_eq!(
            read("git@github.com:sam/shop.git").unwrap(),
            "git@github.com"
        );
        assert_eq!(
            read("ssh://git@10.0.0.4:2222/srv/shop").unwrap(),
            "-p 2222 git@10.0.0.4"
        );
        assert_eq!(read("ssh://[::1]:7/x").unwrap(), "-p 7 ::1");
        assert_eq!(read("work:shop").unwrap(), "work");
        for other in [
            "https://github.com/sam/shop",
            "/srv/shop",
            "./a:b",
            "-oProxyCommand=x:y",
            "ssh://-oProxyCommand=x/y",
            "ssh://a:x/y",
        ] {
            assert_eq!(read(other), None, "{other}");
        }
    }

    #[test]
    fn a_text_counts_only_with_its_checksum() {
        let commit = b"tree 4b82\nauthor Sam <sam@example.org> 1 +0000\n\nFix the tray\n\nMore.\n";
        let sum = digest::digest(&digest::SHA512, commit);
        let read = signed(commit, "sha512", sum.as_ref()).unwrap();
        assert_eq!(
            (read.what, read.title.as_str(), read.author.as_str()),
            ("commit", "Fix the tray", "Sam")
        );
        assert_eq!(signed(commit, "sha256", sum.as_ref()), None);
        assert_eq!(signed(&commit[1..], "sha512", sum.as_ref()), None);
    }
}
