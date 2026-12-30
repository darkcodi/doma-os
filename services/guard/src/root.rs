//! A program wants to be root.

use crate::guard::Guard;
use doma_guard::root::Request;
use doma_guard::{Answer, Entry, Kind, Question, Verdict, clean, command};
use doma_who::Chain;
use std::os::fd::OwnedFd;
use std::path::Path;

/// How long **Everything it starts** is.
const MINUTES: u32 = 15;

/// The programs of the system. A command from elsewhere shows with its whole path, so that `~/bin/ls` can't pass for `ls`.
const OF_THE_SYSTEM: [&str; 6] = [
    "/run/current-system/sw/bin",
    "/run/current-system/sw/sbin",
    "/run/wrappers/bin",
    "/usr/bin",
    "/usr/sbin",
    "/bin",
];

impl Guard {
    /// Whether this may happen without a question, for the first process of the chain. The answer says why.
    pub fn is_free(&self, chain: &Chain, is_typed: bool) -> Option<Answer> {
        if is_typed || chain.typed() {
            return Some(Answer::Typed);
        }
        // A part of Doma has started `sudo` itself. It has the owner's click, or has asked.
        chain.part_of_doma_at(1).map(|_| Answer::Click)
    }

    /// Decides about a command that is about to run as root. `asks` is called before somebody has to click.
    pub async fn root(
        &self,
        request: &Request,
        chain: &Chain,
        who: OwnedFd,
        asks: impl FnOnce(),
    ) -> Verdict {
        let question = question(request);
        if let Some(answer) = self.is_free(chain, request.is_typed) {
            let mut by = self.by(chain);
            by.is_owner = answer == Answer::Typed;
            self.write(Entry {
                kind: Kind::Root,
                program: question.program,
                what: question.what,
                folder: self.short(Path::new(&request.folder)),
                by,
                answer,
                ..Entry::default()
            });
            return Verdict {
                answer,
                until: None,
            };
        }
        asks();
        self.ask(&question, chain, who).await
    }
}

/// What stands in the window and in the log.
pub fn question(request: &Request) -> Question {
    let user = match request.user.as_str() {
        "" => "root".to_owned(),
        user => clean(user, 40),
    };
    let file = Path::new(&request.file);
    let is_known = file
        .parent()
        .is_some_and(|folder| OF_THE_SYSTEM.iter().any(|known| folder == Path::new(known)));
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let arguments = request.words.get(1..).unwrap_or_default();
    let arguments = command(arguments);
    let (program, wants, line) = if request.is_edit {
        let files = command(&request.words);
        ("sudoedit".into(), format!("change this as {user}"), files)
    } else {
        // Its first word can be anything. The file is what starts.
        let program = if is_known {
            name.as_ref()
        } else {
            &request.file
        };
        let program = command(&[program.to_owned()]);
        let line = format!("{program} {arguments}").trim_end().to_owned();
        (program, format!("run this as {user}"), line)
    };
    let mut facts = Vec::new();
    if !request.environment.is_empty() {
        facts.push((
            "With".to_owned(),
            clean(&command(&request.environment), 2000),
        ));
    }
    Question {
        kind: Kind::Root,
        title: "Root".into(),
        icon: "terminal".into(),
        wants,
        what: if request.is_edit {
            line.clone()
        } else {
            arguments
        },
        command: line,
        facts,
        item: String::new(),
        minutes: MINUTES,
        program,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(file: &str, words: &[&str]) -> Request {
        Request {
            file: file.into(),
            words: words.iter().map(|word| word.to_string()).collect(),
            ..Request::default()
        }
    }

    #[test]
    fn the_window_says_exactly_what_starts() {
        let known = request(
            "/run/current-system/sw/bin/systemctl",
            &["systemctl", "restart", "tailscaled"],
        );
        let question = question(&known);
        assert_eq!(question.command, "systemctl restart tailscaled");
        assert_eq!(
            (&*question.program, &*question.what),
            ("systemctl", "restart tailscaled")
        );
        assert_eq!(question.wants, "run this as root");
        assert!(question.facts.is_empty());
        // Its own first word can lie, and so can a program of the same name in another folder.
        let trick = request("/home/sam/bin/ls", &["ls", "a b", "; rm -rf /"]);
        assert_eq!(
            super::question(&trick).command,
            "/home/sam/bin/ls 'a b' '; rm -rf /'"
        );
        let alone = request("/run/current-system/sw/bin/true", &[]);
        assert_eq!(super::question(&alone).command, "true");
    }

    #[test]
    fn what_changes_the_command_stands_there_too() {
        let request = Request {
            user: "postgres".into(),
            environment: vec!["LD_PRELOAD=/tmp/x.so".into()],
            ..request("/run/current-system/sw/bin/psql", &["psql"])
        };
        let question = question(&request);
        assert_eq!(question.wants, "run this as postgres");
        assert_eq!(
            question.facts,
            [("With".into(), "LD_PRELOAD=/tmp/x.so".into())]
        );
        let edit = Request {
            is_edit: true,
            ..super::tests::request("", &["/etc/hosts"])
        };
        let question = super::question(&edit);
        assert_eq!(
            (&*question.wants, &*question.command),
            ("change this as root", "/etc/hosts")
        );
    }
}
