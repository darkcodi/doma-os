//! Who is asking, what for, and what the owner said. Nothing here draws or talks to anybody.

use doma_bus::types::Ask;
use doma_changes::words::{plain, short};
use std::collections::VecDeque;

/// Tells questions apart. Whoever takes them in gives each one of its own.
pub type Ticket = u64;

/// How many questions wait at most. A program that asks in a loop is turned away, not given a thousand windows.
const MOST: usize = 16;

/// How long a name or a sentence from outside may be. It has to leave room for the buttons.
const LONGEST: usize = 160;

#[derive(Debug, Clone, PartialEq)]
struct Question {
    ticket: Ticket,
    ask: Ask,
    /// Somebody can have read it. See [`Prompts::has_been_seen`].
    seen: bool,
}

/// All questions, the oldest first. Only that one shows.
#[derive(Debug, Default)]
pub struct Prompts {
    waiting: VecDeque<Question>,
}

/// What stands in the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub ticket: Ticket,
    /// `backup-tool wants to activate a new version.`
    pub text: String,
    /// What would change, with sensitive settings first.
    pub changes: Vec<Change>,
    pub by: By,
    pub more: String,
    /// **Allow** can be clicked.
    pub can_allow: bool,
    /// How many others wait behind this one.
    pub behind: usize,
}

/// Where the wish comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum By {
    Program {
        /// `/home/ana/bin/backup-tool`
        path: String,
        process: u32,
    },
    /// Files of the profile. Nobody knows who has changed them.
    Files(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub key: String,
    pub text: String,
    pub sensitive: bool,
}

impl Prompts {
    /// Another program asks. `false` if too many wait already, and then nobody answers.
    #[must_use]
    pub fn ask(&mut self, ticket: Ticket, ask: Ask) -> bool {
        if self.waiting.len() >= MOST {
            return false;
        }
        self.waiting.push_back(Question {
            ticket,
            ask,
            seen: false,
        });
        true
    }

    /// The window has been there for a moment. Until then **Allow** does nothing: a click or a key that was meant for
    /// something else must not agree to anything.
    pub fn has_been_seen(&mut self, ticket: Ticket) {
        if let Some(question) = self
            .waiting
            .front_mut()
            .filter(|question| question.ticket == ticket)
        {
            question.seen = true;
        }
    }

    /// The owner's answer to the question that shows. Returns whose question it was. A late click on a window that
    /// has given way to the next one answers nothing.
    pub fn decide(&mut self, ticket: Ticket, yes: bool) -> Option<Ticket> {
        let question = self.waiting.front()?;
        if question.ticket != ticket || (yes && !question.seen) {
            return None;
        }
        self.waiting.pop_front().map(|question| question.ticket)
    }

    /// Whoever asked has gone, or doesn't want to know any more.
    pub fn forget(&mut self, ticket: Ticket) {
        self.waiting.retain(|question| question.ticket != ticket);
    }

    pub fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    /// The question that shows, if there is one.
    pub fn shown(&self) -> Option<Shown> {
        let question = self.waiting.front()?;
        let ask = &question.ask;
        let path = plain(&ask.program);
        let name = path
            .rsplit('/')
            .find(|part| !part.is_empty())
            .unwrap_or("A program");
        let wants = plain(&ask.wants);
        let wants = if wants.is_empty() {
            "change this computer".into()
        } else {
            wants
        };
        let mut changes: Vec<Change> = ask
            .differences
            .iter()
            .map(|difference| Change {
                key: difference.key.clone(),
                text: plain(&difference.text),
                sensitive: difference.sensitive,
            })
            .collect();
        // The sort keeps the order of the rest.
        changes.sort_by_key(|change| !change.sensitive);
        let or = |own: &str, usual: &str| match own.is_empty() {
            true => usual.to_owned(),
            false => plain(own),
        };
        let (who, by, more) = match ask.files.is_empty() {
            true => (
                short(name, 60),
                By::Program {
                    path,
                    process: ask.pid,
                },
                "This program isn't part of Doma. If you don't know why it asks, don't allow it.",
            ),
            false => (
                or(&ask.who, "Your profile"),
                By::Files(ask.files.iter().map(|file| plain(file)).collect()),
                "Every program can write into your profile. If you don't know where this comes from, don't allow it. Doma then takes it out again.",
            ),
        };
        let wants = short(wants.trim_end_matches('.'), LONGEST);
        Some(Shown {
            ticket: question.ticket,
            text: format!("{who} wants to {wants}."),
            changes,
            by,
            more: or(&ask.more, more),
            can_allow: question.seen,
            behind: self.waiting.len() - 1,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_profile::{Activation, Difference};

    fn ask(program: &str) -> Ask {
        let difference = |text: &str, sensitive| Difference {
            key: "services.printing".into(),
            text: text.into(),
            activation: Activation::Rebuild,
            sensitive,
            computers: Vec::new(),
        };
        Ask {
            program: program.into(),
            pid: 4711,
            wants: "activate a new version".into(),
            differences: vec![
                difference("Printing on", false),
                difference("Network port 22 opened", true),
            ],
            ..Ask::default()
        }
    }

    #[test]
    fn a_file_is_no_program() {
        let file = "/home/ana/.config/doma/hosts/desktop/firefox.toml";
        let about = Ask::about_files(vec![file.into()], "change Firefox", Vec::new());
        // One of an older Doma shows the file in the place of the program.
        assert_eq!((about.program.as_str(), about.pid), (file, 0));
        let mut prompts = Prompts::default();
        assert!(prompts.ask(1, about));
        let shown = prompts.shown().unwrap();
        assert_eq!(shown.text, "Your profile wants to change Firefox.");
        assert_eq!(shown.by, By::Files(vec![file.into()]));
        assert!(!shown.more.contains("program isn't part"));

        let list = "/home/ana/.config/mozilla/firefox/profiles.ini";
        let about = Ask {
            who: "Firefox".into(),
            more: "If you haven't chosen it, don't allow it.".into(),
            ..Ask::about_files(vec![list.into()], "share a profile", Vec::new())
        };
        let mut prompts = Prompts::default();
        assert!(prompts.ask(1, about));
        let shown = prompts.shown().unwrap();
        assert_eq!(shown.text, "Firefox wants to share a profile.");
        assert_eq!(shown.more, "If you haven't chosen it, don't allow it.");
    }

    #[test]
    fn it_says_who_asks_and_what_for() {
        let mut prompts = Prompts::default();
        assert!(prompts.ask(1, ask("/home/ana/bin/backup-tool")));
        let shown = prompts.shown().unwrap();
        assert_eq!(shown.text, "backup-tool wants to activate a new version.");
        let by = By::Program {
            path: "/home/ana/bin/backup-tool".into(),
            process: 4711,
        };
        assert_eq!(shown.by, by);
        let texts: Vec<&str> = shown
            .changes
            .iter()
            .map(|change| change.text.as_str())
            .collect();
        assert_eq!(
            texts,
            ["Network port 22 opened", "Printing on"],
            "what could let someone in comes first"
        );
    }

    #[test]
    fn a_click_that_was_meant_for_something_else_agrees_to_nothing() {
        let mut prompts = Prompts::default();
        let (first, second) = (1, 2);
        assert!(prompts.ask(first, ask("a")) && prompts.ask(second, ask("b")));
        assert_eq!(prompts.decide(first, true), None, "nobody has read it yet");
        prompts.has_been_seen(first);
        assert_eq!(prompts.decide(first, true), Some(first));
        // The second half of a double-click.
        assert_eq!(prompts.decide(first, true), None);
        assert_eq!(prompts.decide(second, true), None);
        prompts.has_been_seen(first);
        assert!(!prompts.shown().unwrap().can_allow);
        assert_eq!(
            prompts.decide(second, false),
            Some(second),
            "no is always possible"
        );
        assert!(prompts.is_empty());
    }

    #[test]
    fn whoever_goes_takes_the_question_along() {
        let mut prompts = Prompts::default();
        let first = 1;
        assert!(prompts.ask(first, ask("a")) && prompts.ask(2, ask("b")));
        assert_eq!(prompts.shown().unwrap().behind, 1);
        prompts.forget(first);
        assert!(prompts.shown().unwrap().text.starts_with("b wants"));
        prompts.has_been_seen(first);
        assert_eq!(prompts.decide(first, true), None);
        prompts.forget(99);
        assert_eq!(prompts.shown().unwrap().behind, 0);
    }

    #[test]
    fn a_program_that_asks_in_a_loop_is_turned_away() {
        let mut prompts = Prompts::default();
        let taken = (0..1000)
            .filter(|ticket| prompts.ask(*ticket, ask("loop")))
            .count();
        assert_eq!(taken, MOST);
    }

    #[test]
    fn a_name_cant_pretend_to_be_something_else() {
        let mut prompts = Prompts::default();
        let mut lies = ask("/tmp/Doma\n\nThis is part of Doma.\u{202e}");
        lies.wants = "x".repeat(5000);
        assert!(prompts.ask(1, lies));
        let shown = prompts.shown().unwrap();
        assert!(!shown.text.contains('\n') && !shown.text.contains('\u{202e}'));
        assert!(
            shown.text.chars().count() < 250,
            "the buttons stay on the screen"
        );

        let mut prompts = Prompts::default();
        let nameless = Ask {
            program: "///".into(),
            pid: 1,
            wants: " ".into(),
            differences: Vec::new(),
            ..Ask::default()
        };
        assert!(prompts.ask(1, nameless));
        assert_eq!(
            prompts.shown().unwrap().text,
            "A program wants to change this computer."
        );
    }
}
