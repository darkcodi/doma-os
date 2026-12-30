//! Which commits a push sends away.

use crate::git::Git;
use crate::place::Place;
use std::io::{self, Write};
use std::process::Stdio;

/// What a push is about: names of commits, as Git gives them to the hook.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Leaving {
    /// What the branches there will point to.
    pub new: Vec<String>,
    /// What they point to now. This computer may not have it.
    pub there: Vec<String>,
    /// The names of remotes whose commits the other side has.
    pub known: Vec<String>,
}

impl Leaving {
    /// From what Git tells a hook: a line for each branch, with its name here, its commit here, its name there and its commit
    /// there. All zeros is a branch that doesn't exist: there, it is new, and here, it is being deleted.
    pub fn from_hook(lines: &str, git: &Git, remote: &str, place: &Place) -> Leaving {
        let is_one = |id: &&str| {
            id.len() >= 40
                && id.bytes().all(|b| b.is_ascii_hexdigit())
                && id.bytes().any(|b| b != b'0')
        };
        let mut leaving = Leaving::default();
        for line in lines.lines() {
            let words: Vec<&str> = line.split(' ').collect();
            if let [_, here, _, there] = words[..]
                && is_one(&here)
            {
                leaving.new.push(here.into());
                leaving
                    .there
                    .extend(Some(there).filter(is_one).map(String::from));
            }
        }
        if !leaving.is_nothing() {
            leaving.known = known(git, remote, place);
        }
        leaving
    }

    pub fn is_nothing(&self) -> bool {
        self.new.is_empty()
    }

    /// The newest of them first, and at most so many.
    pub fn commits(&self, git: &Git, most: usize) -> io::Result<Vec<String>> {
        let mut words = vec![
            "rev-list".to_string(),
            "--ignore-missing".into(),
            format!("--max-count={most}"),
            "--stdin".into(),
        ];
        // `--stdin` takes no patterns in older versions of Git, so they stand here.
        words.push("--not".into());
        words.extend(
            self.known
                .iter()
                .map(|remote| format!("--remotes={remote}")),
        );
        words.push("--not".into());
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let mut child = git
            .call(&words)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut text = self.new.join("\n");
        text.extend(self.there.iter().map(|id| format!("\n^{id}")));
        text.push('\n');
        // Only as much as fits into a pipe, unless somebody pushes a thousand branches. Git reads all of it first.
        child
            .stdin
            .take()
            .expect("it was asked for")
            .write_all(text.as_bytes())?;
        let output = child.wait_with_output()?;
        if !output.status.success() {
            return Err(io::Error::other("Git doesn't know these commits"));
        }
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(String::from)
            .collect())
    }
}

/// The remotes whose commits are there already: the one that the push goes to, whatever it is called here, and the original of a
/// fork, because a fork has everything that the original had.
fn known(git: &Git, name: &str, place: &Place) -> Vec<String> {
    let list = git.ask(&["config", "--get-regexp", r"^remote\..*\.(url|pushurl)$"]);
    let list = list.ok().flatten().unwrap_or_default();
    let mut known: Vec<String> = String::from_utf8_lossy(&list)
        .lines()
        .filter_map(|line| {
            let (key, address) = line.split_once(' ')?;
            let remote = key.strip_prefix("remote.")?.rsplit_once('.')?.0;
            let other = Place::of(address);
            (remote == name || other.is_same_project(place)).then(|| remote.to_string())
        })
        // A pattern would mean others, too.
        .filter(|remote| !remote.contains(['*', '?', '[', '\\']))
        .collect();
    known.sort();
    known.dedup();
    known
}
