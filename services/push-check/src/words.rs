//! What people and agents read about a key in a push.

use crate::git::Git;
use crate::look::{At, Key};
use crate::place::{Place, Reach};
use serde_json::{Value, json};
use std::fmt::Write;

/// So many keys are named. More of them say nothing new.
const MOST: usize = 10;

/// Why a push has to stay here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The owner said so.
    No,
    /// The window was open, and nobody clicked, or nobody waited any longer.
    Silence,
    /// A session over the network, or none at all.
    NoDesktop,
    /// The program with the window doesn't work.
    NoWindow,
}

/// Everything that is known about a push with a key in it.
pub struct Said<'a> {
    pub git: &'a Git,
    pub place: &'a Place,
    pub reach: Reach,
    pub keys: &'a [Key],
    /// What the branches there would point to.
    pub tips: &'a [String],
    pub is_git_push: bool,
}

/// Names of files and commits can come from strangers, and go to a terminal here. Nothing invisible stays, and nothing that turns
/// the words around.
fn clean(text: &str, most: usize) -> String {
    let is_odd = |c: char| {
        c.is_control()
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}')
    };
    let mut clean: String = text
        .chars()
        .take(most)
        .map(|c| if is_odd(c) { '?' } else { c })
        .collect();
    if text.chars().nth(most).is_some() {
        clean.push_str("...");
    }
    clean
}

fn path(at: &At) -> String {
    clean(&String::from_utf8_lossy(&at.path), 200)
}

fn short(commit: &str) -> &str {
    &commit[..commit.len().min(8)]
}

impl Said<'_> {
    /// `a password`, `a key`, `3 keys`
    fn what(&self) -> String {
        match self.keys {
            [one] if one.kind.name().ends_with("password") => "a password".into(),
            [_] => "a key".into(),
            more => format!("{} keys", more.len()),
        }
    }

    /// How many commits have added them.
    fn commits(&self) -> usize {
        let mut all: Vec<&str> = self
            .keys
            .iter()
            .flat_map(|key| &key.places)
            .map(|at| at.commit.as_str())
            .collect();
        all.sort_unstable();
        all.dedup();
        all.len()
    }

    /// `, which is public`
    fn reach(&self) -> &'static str {
        match self.reach {
            Reach::Public => ", which is public",
            Reach::Private => ", which is private",
            Reach::Unknown => ". Doma can't tell whether it is public",
        }
    }

    /// For `doma-question push`.
    pub fn question(&self) -> Value {
        let keys = self.keys.iter().map(|key| {
            let at = &key.places[0];
            json!({ "file": path(at), "line": at.line, "key": key.shown })
        });
        let head = match self.commits() {
            1 => format!("This commit has {} in it.", self.what()),
            _ => format!("These commits have {} in them.", self.what()),
        };
        json!({
            "title": format!("Push to {}", clean(self.place.host(), 60)),
            "head": head,
            "keys": keys.collect::<Vec<_>>(),
            "to": format!("{}{}", clean(self.place.project(), 100), self.reach()),
        })
    }

    fn subject(&self, commit: &str) -> String {
        let subject = self
            .git
            .line(&[
                "log",
                "--no-walk",
                "--format=%s",
                "--no-show-signature",
                commit,
            ])
            .unwrap_or_default();
        clean(&subject, 60)
    }

    /// Whoever pushed with Git reads it in a terminal. In a window of Doma, one sentence is enough.
    pub fn text(&self, why: Why) -> String {
        if self.is_git_push {
            self.for_terminal(why)
        } else {
            self.for_window(why)
        }
    }

    fn for_window(&self, why: Why) -> String {
        let at = &self.keys[0].places[0];
        let first = format!("{}, line {} ({})", path(at), at.line, self.keys[0].shown);
        let more = match self.keys.len() - 1 {
            0 => String::new(),
            1 => ", and one more".into(),
            more => format!(", and {more} more"),
        };
        let asked = match why {
            Why::No | Why::Silence => "",
            Why::NoDesktop | Why::NoWindow => " Doma couldn't ask you about it.",
        };
        format!(
            "Your versions stay here, because there is {} in them: {first}{more}.{asked}",
            self.what()
        )
    }

    fn for_terminal(&self, why: Why) -> String {
        let is = if self.keys.len() == 1 { "is" } else { "are" };
        let mut text = format!(
            "Doma stopped this push, because there {is} {} in it.\n",
            self.what()
        );
        for key in self.keys.iter().take(MOST) {
            let at = &key.places[0];
            let _ = writeln!(
                text,
                "\n  {}, line {}: {} ({})",
                path(at),
                at.line,
                key.shown,
                key.kind.name()
            );
            let _ = write!(
                text,
                "  in commit {} \"{}\"",
                short(&at.commit),
                self.subject(&at.commit)
            );
            let others = key
                .places
                .iter()
                .filter(|other| other.commit != at.commit)
                .count();
            let _ = match others {
                0 => writeln!(text),
                1 => writeln!(text, ", and in one more"),
                _ => writeln!(text, ", and in {others} more"),
            };
        }
        if self.keys.len() > MOST {
            let _ = writeln!(text, "\n  and {} more", self.keys.len() - MOST);
        }
        let (project, host) = (
            clean(self.place.project(), 100),
            clean(self.place.host(), 60),
        );
        let _ = writeln!(
            text,
            "\nIt would go to {project} on {host}{}.",
            self.reach()
        );
        text.push_str(match why {
            Why::No => {
                "The owner of this computer was asked and said no. Don't push it in another way.\n"
            }
            Why::Silence => "A window asked, and nobody answered.\n",
            Why::NoDesktop => "Nobody could be asked, because there is no desktop here.\n",
            Why::NoWindow => "Nobody could be asked, because the window didn't open.\n",
        });
        text.push('\n');
        text.push_str(&self.way_out());
        if why != Why::No {
            text.push_str("If it is no key, or may be read there: git push --no-verify\n");
        }
        text
    }

    /// What helps depends on which commit has it: the last one is easy to change, and an earlier one isn't.
    fn way_out(&self) -> String {
        let places = || self.keys.iter().flat_map(|key| &key.places);
        let is_last_only = places().all(|at| self.tips.contains(&at.commit));
        let first = places()
            .last()
            .map(|at| short(&at.commit))
            .unwrap_or_default();
        let how = if is_last_only {
            "Take it out of the file, and then change the commit: git commit --amend\nA new commit on top isn't enough, because the old one would go along.".to_string()
        } else {
            format!(
                "Taking it out in a new commit isn't enough, because the old one goes along and has it. Change commit {first}, for \
                 example with: git rebase -i {first}^"
            )
        };
        format!(
            "{how}\nIf anybody could have read it already, get a new one, and make the old one invalid.\n"
        )
    }
}
