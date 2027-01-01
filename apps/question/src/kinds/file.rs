//! A program was refused something that is protected, and the owner has clicked **Allow…** in the balloon, or something wants to change the
//! list. `docs/PROTECTED_FILES.md` says what each answer means.
//!
//! Out: [`doma_guard::Said`]. There is no **Once** in here: a program opens a file many times, and what was refused is over anyway.

use super::{facts, sentence, time, waiting};
use crate::sheet::{Button, Kind, Part, Reply, Sheet};
use doma_ask::words;
use doma_guard::{Answer, Said, Shown};
use serde_json::{Value, json};

pub struct File {
    shown: Shown,
    /// What each choice answers.
    choices: Vec<(String, Answer)>,
    /// Which of the other things are ticked.
    also: Vec<bool>,
}

impl File {
    pub fn new(shown: Shown) -> File {
        let question = &shown.question;
        let mut choices = Vec::new();
        if !question.for_good.is_empty() {
            choices.push(("From now on".to_owned(), Answer::Always));
        }
        if let (Some(time), false) = (time(question.minutes), question.for_now.is_empty()) {
            let who = words::app(&question.for_now);
            let words = format!("{who} and everything it starts, for {time}");
            choices.push((words, Answer::Until));
        }
        let also = vec![false; question.also.len()];
        File {
            shown,
            choices,
            also,
        }
    }

    fn said(&self, answer: Answer) -> Value {
        let ids = self.shown.question.also.iter().map(|(id, _)| id.clone());
        let ticked = ids.zip(&self.also).filter(|(_, on)| **on);
        let also = match answer.is_yes() {
            true => ticked.map(|(id, _)| id).collect(),
            false => Vec::new(),
        };
        json!(Said { answer, also })
    }
}

impl Kind for File {
    fn sheet(&self) -> Sheet {
        let question = &self.shown.question;
        let named = |text: &str, other: &str| match text {
            "" => other.to_owned(),
            text => doma_guard::clean(text, 60),
        };
        let mut buttons = vec![Button::new("deny", "Don't allow")];
        if !self.choices.is_empty() {
            buttons.insert(0, Button::new("allow", "Allow").on_return());
        }
        Sheet {
            title: named(&question.title, "Protected files"),
            icon: named(&question.icon, "protected-files"),
            head: sentence(&self.shown) + ".",
            body: [facts(&self.shown, false)]
                .into_iter()
                .chain(waiting(&self.shown))
                .collect(),
            choices: self
                .choices
                .iter()
                .map(|(words, _)| words.clone())
                .collect(),
            note: String::new(),
            buttons,
        }
    }

    fn below(&self) -> Vec<Part> {
        let question = &self.shown.question;
        let mut below = Vec::new();
        if !question.note.is_empty() {
            below.push(Part::Text(doma_guard::clean(&question.note, 300)));
        }
        if !question.also.is_empty() {
            let boxes = question.also.iter().zip(&self.also);
            below.push(Part::Boxes {
                head: "It was refused these lately, too. Allow them as well?".into(),
                boxes: boxes
                    .map(|((_, words), on)| (doma_guard::clean(words, 80), *on))
                    .collect(),
            });
        }
        below
    }

    fn tick(&mut self, at: usize, on: bool) {
        if let Some(own) = self.also.get_mut(at) {
            *own = on;
        }
    }

    fn click(&mut self, button: &str, choice: usize) -> Reply {
        let answer = match (button, self.choices.get(choice)) {
            ("allow", Some((_, answer))) => *answer,
            _ => Answer::No,
        };
        Reply::Answer(self.said(answer))
    }

    fn closed(&self) -> Value {
        self.said(Answer::No)
    }
}
