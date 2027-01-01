//! A program wants to run something as root.

use super::{allow_or_not, choices, facts, plain, said, sentence, waiting};
use crate::sheet::{Kind, Part, Reply, Sheet};
use doma_guard::{Answer, Shown};
use serde_json::Value;

pub struct Root(pub Shown);

impl Kind for Root {
    fn sheet(&self) -> Sheet {
        let question = &self.0.question;
        let mut body = Vec::new();
        // A line break in it separates commands, so it has to be seen.
        let lines = question.command.lines().map(|line| {
            let most = line.chars().count();
            doma_guard::clean(line, most)
        });
        let command = lines.collect::<Vec<_>>().join(" ¶ ");
        let end = if command.is_empty() { "." } else { ":" };
        if !command.is_empty() {
            body.push(Part::Exactly(command));
        }
        body.push(facts(&self.0, true));
        body.extend(waiting(&self.0));
        Sheet {
            title: if question.title.is_empty() {
                "Root".into()
            } else {
                question.title.clone()
            },
            icon: "terminal".into(),
            head: sentence(&self.0) + end,
            body,
            choices: choices(&self.0),
            note: String::new(),
            buttons: allow_or_not(),
        }
    }

    fn click(&mut self, button: &str, choice: usize) -> Reply {
        said(button, choice)
    }

    fn closed(&self) -> Value {
        plain(Answer::No)
    }
}
