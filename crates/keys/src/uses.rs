//! What somebody wants to do with an entry, or has done: the words of the window that asks, and those of the log.
//!
//! The names in here come from programs and from strangers. [`Use::question`] and [`Use::line`] clean them, and nobody else shows them.

use crate::{Id, Row};
use doma_guard::{Answer, By, Entry, Kind, Question, clean};

/// A permission for everything that a program starts lasts so long.
pub const MINUTES: u32 = 240;
/// A server hangs up while a window is open. GitHub waited for 110 seconds and had gone after 170, and a yes after that does nothing.
pub const SERVER_WAITS: u32 = 100;

/// A server that `ssh` has reached.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Server {
    /// `github.com`, `10.0.0.4`. What the program says, if nobody knows the key of the server.
    pub name: String,
    /// It has shown its key, and that is the one that this computer knows by this name.
    pub is_proven: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Use {
    /// `git push`. Only the server and the key are certain. The rest is what Git says.
    Push {
        server: Server,
        /// `sam/shop`
        repository: String,
        /// Branches and tags.
        to: Vec<String>,
        commits: Option<u32>,
        /// It replaces what is there, or takes it away.
        is_forced: bool,
    },
    Fetch {
        server: Server,
        repository: String,
    },
    /// `ssh`, without a command or with one.
    SignIn {
        server: Server,
        user: String,
        command: String,
    },
    /// A commit or a tag, whose text was compared with its checksum. Without a `title`, nobody knows what gets signed.
    Sign {
        /// `commit`, `tag`
        what: String,
        title: String,
        author: String,
        /// Where the project pushes to. A permission to push there covers this, too, so that one piece of work is one window.
        server: String,
    },
    /// `gh`, whose token stays here.
    GitHub {
        /// `gh pr list`
        command: String,
        only_reads: bool,
        /// `the repository sam/shop`. Asks each time.
        deletes: Option<String>,
    },
    /// `cargo publish`, or `yank`. Nobody can undo it, so it asks each time.
    Publish {
        /// `publish`, `yank`
        what: String,
        /// `parser 1.2.0`
        package: String,
        /// `crates.io`
        registry: String,
    },
    /// `doma keys run`: a command gets these values.
    Start {
        command: String,
        values: Vec<String>,
    },
    /// A program gets the key itself, such as Docker, AWS, or Git over https.
    Read {
        /// `ghcr.io`
        server: String,
    },
    /// `doma keys get`: it goes to the terminal, or to whatever reads the output.
    Print,
    /// An app wants what another one has saved.
    AppPassword {
        /// The one that has saved it.
        of: String,
        label: String,
    },
    /// A program puts something in.
    Keep {
        /// The names of the secret ones.
        values: Vec<String>,
        replaces: bool,
    },

    // From here on, it is a click that does it, and nobody asks.
    /// In Firefox.
    Fill {
        site: String,
    },
    Passkey {
        site: String,
    },
    NewPasskey {
        site: String,
    },
    /// From Firefox, by the balloon.
    Save {
        site: String,
    },
    Show {
        field: String,
    },
    Copy {
        field: String,
    },
    /// All of it as a file. It isn't about one entry.
    Export,
}

/// `GitHub`, for a sentence.
fn known(server: &str) -> &str {
    match server {
        "github.com" => "GitHub",
        "gitlab.com" => "GitLab",
        "codeberg.org" => "Codeberg",
        other => other,
    }
}

fn plural(count: usize, one: &str) -> String {
    match count {
        1 => format!("1 {one}"),
        count => format!("{count} {one}s"),
    }
}

fn name(text: &str) -> String {
    clean(text, 60)
}

/// `a, b, c and 3 more`
fn listed(names: &[String]) -> String {
    let shown: Vec<String> = names.iter().take(3).map(|one| name(one)).collect();
    match names.len().saturating_sub(shown.len()) {
        0 => shown.join(", "),
        more => format!("{} and {more} more", shown.join(", ")),
    }
}

impl Use {
    /// What a permission is about: the entry, and for a server only this one. So a yes for GitHub is worth nothing at another server.
    pub fn item(&self, id: &Id) -> String {
        match self {
            Use::Push { server, .. } | Use::Fetch { server, .. } | Use::SignIn { server, .. } => {
                format!("{id}@{}", server.name)
            }
            Use::Sign { server, .. } if !server.is_empty() => format!("{id}@{server}"),
            _ => id.to_string(),
        }
    }

    /// The program gets the value itself. It could have kept it, so after a bad program such an entry has to be replaced.
    pub fn is_seen(&self) -> bool {
        matches!(
            self,
            Use::Publish { .. }
                | Use::Start { .. }
                | Use::Read { .. }
                | Use::Print
                | Use::AppPassword { .. }
        )
    }

    /// How long **Everything it starts** would last. 0: only **Once** is offered.
    pub fn minutes(&self) -> u32 {
        match self {
            Use::Publish { .. } | Use::Print | Use::Keep { .. } => 0,
            Use::GitHub {
                deletes: Some(_), ..
            } => 0,
            _ => MINUTES,
        }
    }

    /// The column **What** of the log: `Push to github.com`.
    pub fn short(&self) -> String {
        match self {
            Use::Push { server, .. } => format!("Push to {}", name(&server.name)),
            Use::Fetch { server, .. } => format!("Fetch from {}", name(&server.name)),
            Use::SignIn { server, .. } => format!("Sign in at {}", name(&server.name)),
            Use::Sign { what, title, .. } if !title.is_empty() => format!("Sign a {}", name(what)),
            Use::Sign { .. } => "Sign something".into(),
            Use::GitHub { command, .. } => clean(command, 80),
            Use::Publish { what, package, .. } if what == "yank" => {
                format!("Yank {}", name(package))
            }
            Use::Publish { package, .. } => format!("Publish {}", name(package)),
            Use::Start { values, .. } => format!("Start with {}", plural(values.len(), "value")),
            Use::Read { server } => format!("Read {}", name(server)),
            Use::Print => "Print it".into(),
            Use::AppPassword { of, .. } => format!("Read a password of {}", name(of)),
            Use::Keep { .. } => "Put it in".into(),
            Use::Fill { site } => format!("Filled in at {}", name(site)),
            Use::Passkey { site } => format!("Passkey for {}", name(site)),
            Use::NewPasskey { site } => format!("New passkey for {}", name(site)),
            Use::Save { site } => format!("Saved for {}", name(site)),
            Use::Show { field } => format!("Showed: {}", name(crate::label(field))),
            Use::Copy { field } => format!("Copied: {}", name(crate::label(field))),
            Use::Export => "Exported everything".into(),
        }
    }

    /// The line **What**, exactly: `3 commits to fix-tray in darkcodi/doma-os`.
    pub fn exact(&self) -> String {
        match self {
            Use::Push {
                repository,
                to,
                commits,
                is_forced,
                ..
            } => {
                let to = listed(to);
                let what = match commits {
                    Some(commits) => plural(*commits as usize, "commit"),
                    None => "Commits".into(),
                };
                let to = match to.is_empty() {
                    true => String::new(),
                    false => format!(" to {to}"),
                };
                let replaces = match is_forced {
                    true => ", replaces what is there",
                    false => "",
                };
                format!("{what}{to}{}{replaces}", inside(repository))
            }
            Use::Fetch { repository, .. } => format!("What is new{}", inside(repository)),
            Use::SignIn { user, command, .. } => match command.is_empty() {
                true => format!("As {}", name(user)),
                false => format!("As {}, to run {}", name(user), clean(command, 200)),
            },
            Use::Sign { title, author, .. } if !title.is_empty() => {
                format!("“{}” by {}", clean(title, 80), name(author))
            }
            Use::Sign { .. } => "Doma can't find out what it is".into(),
            Use::GitHub {
                command,
                only_reads,
                deletes,
            } => match (deletes, only_reads) {
                (Some(what), _) => format!("{}, deletes {}", clean(command, 200), name(what)),
                (None, true) => format!("{}, which only reads", clean(command, 200)),
                (None, false) => clean(command, 200),
            },
            Use::Publish {
                package, registry, ..
            } => format!("{} at {}", name(package), name(registry)),
            Use::Start { command, values } => {
                let count = plural(values.len(), "value");
                format!("{}, with {count}: {}", clean(command, 200), listed(values))
            }
            Use::Keep { values, replaces } => {
                let end = match replaces {
                    true => ", in place of what is there",
                    false => "",
                };
                format!("{}{end}", listed(values))
            }
            Use::AppPassword { label, .. } => clean(label, 200),
            _ => String::new(),
        }
    }

    /// `push to GitHub`, after the name of the program.
    fn wants(&self, title: &str) -> String {
        let at = |server: &Server| name(known(&server.name));
        match self {
            Use::Push { server, .. } => format!("push to {}", at(server)),
            Use::Fetch { server, .. } => format!("fetch from {}", at(server)),
            Use::SignIn { server, .. } => format!("sign in at {}", at(server)),
            Use::Sign { what, title, .. } if !title.is_empty() => format!("sign a {}", name(what)),
            Use::Sign { .. } => "sign something".into(),
            Use::GitHub {
                deletes: Some(what),
                ..
            } => format!("delete {}", name(what)),
            Use::GitHub { .. } => "use GitHub".into(),
            Use::Publish {
                what,
                package,
                registry,
            } => {
                let what = if what == "yank" { "yank" } else { "publish" };
                format!("{what} {} at {}", name(package), name(registry))
            }
            Use::Start { .. } => format!("start with the values of {title}"),
            Use::Read { server } => format!("have the key for {}", name(server)),
            Use::Print => format!("read {title}"),
            Use::AppPassword { of, .. } => format!("have a password of {}", name(of)),
            Use::Keep { replaces: true, .. } => format!("change “{title}” in Doma Keys"),
            Use::Keep { .. } => format!("put “{title}” into Doma Keys"),
            _ => clean(&self.short(), 100),
        }
    }

    /// What the owner is asked, through the guard. `at_work` is the program that gets the value itself, such as `cargo`.
    pub fn question(&self, row: &Row, at_work: &str) -> Question {
        let title = name(&row.title);
        let server = match self {
            Use::Push { server, .. } | Use::Fetch { server, .. } | Use::SignIn { server, .. } => {
                Some(server)
            }
            _ => None,
        };
        let mut facts = Vec::new();
        let mut fact = |name: &str, text: String| {
            if !text.is_empty() {
                facts.push((name.to_owned(), text));
            }
        };
        fact("What", self.exact());
        if server.is_some_and(|server| !server.is_proven) {
            fact("Server", "Nobody has checked that it is this one".into());
        }
        if !matches!(self, Use::Keep { .. }) {
            let stays = match self.is_seen() {
                true if at_work.is_empty() => "which the program gets to see".into(),
                true => format!("which {} gets to see", name(at_work)),
                false => "which stays here".to_owned(),
            };
            fact("Key", format!("“{title}”, {stays}"));
        }
        let on = match self {
            Use::GitHub { .. } => "GitHub".into(),
            Use::Publish { registry, .. } => name(registry),
            Use::Read { server } => name(server),
            _ => server.map_or_else(|| title.clone(), |server| name(known(&server.name))),
        };
        Question {
            kind: Kind::Key,
            title: match self {
                Use::Sign { .. } => "Signature".into(),
                Use::Keep { .. } => "Doma Keys".into(),
                Use::AppPassword { .. } => "Password of an app".into(),
                _ => format!("Key for {on}"),
            },
            icon: "key".into(),
            wants: self.wants(&title),
            facts,
            item: self.item(&row.id),
            minutes: if row.asks_always { 0 } else { self.minutes() },
            seconds: match (server, self) {
                (Some(_), _) | (_, Use::GitHub { .. }) => SERVER_WAITS,
                _ => 0,
            },
            program: self.short(),
            what: self.exact(),
            used: title,
            seen: self.is_seen(),
            ..Question::default()
        }
    }

    /// A line for the log, for something that nobody was asked about. For [`Kind::Key`], `program` has the short words of what was done,
    /// and `what` the exact ones.
    pub fn line(&self, row: Option<&Row>, by: &By, answer: Answer) -> Entry {
        Entry {
            kind: Kind::Key,
            program: self.short(),
            what: self.exact(),
            by: by.clone(),
            answer,
            item: row.map(|row| self.item(&row.id)).unwrap_or_default(),
            used: row.map(|row| name(&row.title)).unwrap_or_default(),
            seen: self.is_seen(),
            ..Entry::default()
        }
    }
}

fn inside(repository: &str) -> String {
    match repository.is_empty() {
        true => String::new(),
        false => format!(" in {}", clean(repository, 80)),
    }
}

/// Which entry a line of the log or a permission is about, and at which server. The other way round is [`Use::item`].
pub fn entry_of(item: &str) -> Option<(Id, Option<&str>)> {
    match item.split_once('@') {
        Some((id, server)) => Some((Id::parse(id)?, Some(server))),
        None => Some((Id::parse(item)?, None)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::content;

    fn row(title: &str) -> Row {
        let rows = content::rows(&content::now());
        rows.into_iter().find(|row| row.title == title).unwrap()
    }

    fn github() -> Server {
        Server {
            name: "github.com".into(),
            is_proven: true,
        }
    }

    /// `docs/images/security-options/key-question.png`
    #[test]
    fn the_question_about_a_push_is_the_approved_one() {
        let push = Use::Push {
            server: github(),
            repository: "darkcodi/doma-os".into(),
            to: vec!["fix-tray".into()],
            commits: Some(3),
            is_forced: false,
        };
        let pc = row("PC");
        let question = push.question(&pc, "");
        assert_eq!(question.title, "Key for GitHub");
        assert_eq!(question.wants, "push to GitHub");
        let facts = [
            ("What", "3 commits to fix-tray in darkcodi/doma-os"),
            ("Key", "“PC”, which stays here"),
        ];
        let facts = facts.map(|(name, text)| (name.to_owned(), text.to_owned()));
        assert_eq!(question.facts, facts);
        assert_eq!((question.minutes, question.seconds), (240, 100));
        assert_eq!(question.item, format!("{}@github.com", pc.id));
        assert_eq!((question.used.as_str(), question.seen), ("PC", false));
    }

    #[test]
    fn a_yes_covers_no_other_server_and_no_other_key() {
        let at = |name: &str| Use::Fetch {
            server: Server {
                name: name.into(),
                is_proven: true,
            },
            repository: String::new(),
        };
        let sign = |server: &str| Use::Sign {
            what: "commit".into(),
            title: "Fix".into(),
            author: "Sam".into(),
            server: server.into(),
        };
        let (pc, server) = (row("PC").id, row("Server").id);
        assert_ne!(at("github.com").item(&pc), at("10.0.0.4").item(&pc));
        assert_ne!(at("github.com").item(&pc), at("github.com").item(&server));
        // Committing and pushing is one window.
        assert_eq!(at("github.com").item(&pc), sign("github.com").item(&pc));
        assert_ne!(at("github.com").item(&pc), sign("").item(&pc));
        let item = at("github.com").item(&pc);
        assert_eq!(entry_of(&item), Some((pc.clone(), Some("github.com"))));
        assert_eq!(entry_of(pc.as_str()), Some((pc.clone(), None)));
        assert_eq!(entry_of("run as root"), None);
    }

    #[test]
    fn what_cant_be_undone_asks_each_time() {
        let publish = Use::Publish {
            what: "publish".into(),
            package: "parser 1.2.0".into(),
            registry: "crates.io".into(),
        };
        let delete = Use::GitHub {
            command: "gh repo delete sam/shop".into(),
            only_reads: false,
            deletes: Some("the repository sam/shop".into()),
        };
        let question = publish.question(&row("crates.io"), "cargo");
        assert_eq!(question.wants, "publish parser 1.2.0 at crates.io");
        assert_eq!(question.facts[1].1, "“crates.io”, which cargo gets to see");
        assert_eq!((question.minutes, question.seen), (0, true));
        let question = delete.question(&row("gh"), "");
        assert_eq!(question.wants, "delete the repository sam/shop");
        assert_eq!(question.minutes, 0);

        let mut always = row("PC");
        always.asks_always = true;
        let fetch = Use::Fetch {
            server: github(),
            repository: "sam/shop".into(),
        };
        assert_eq!(fetch.question(&always, "").minutes, 0);
    }

    #[test]
    fn nobody_can_fake_a_line_of_the_window() {
        let push = Use::Push {
            server: Server {
                name: "evil.example\nKey: none".into(),
                is_proven: false,
            },
            repository: "a\u{202e}b".into(),
            to: vec!["x\ny".into()],
            commits: None,
            is_forced: true,
        };
        let question = push.question(&row("PC"), "");
        let texts = question.facts.iter().map(|(_, text)| text);
        for text in texts.chain([&question.title, &question.wants, &question.what]) {
            assert!(!text.contains(['\n', '\u{202e}']), "{text:?}");
        }
        assert!(question.facts.iter().any(|(name, _)| name == "Server"));
        assert!(question.what.ends_with("replaces what is there"));
    }
}
